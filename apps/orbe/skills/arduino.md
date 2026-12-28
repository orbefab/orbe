# orbe: arduino

Load this to build `nano-board`, `uno-board` or `pro-mini-board` firmware, or for a chip warning. orbe never compiles. Build with arduino-cli and name the `.hex` in the scene.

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

The Nano's FQBN is `arduino:avr:nano`. For the Uno, use `arduino:avr:uno`, and for the Pro Mini `arduino:avr:pro:cpu=16MHzatmega328`.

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

`orbe part <board>` prints a board's summary, pins, ratings and what it leaves out. The Pro Mini has no USB: power it on RAW or VCC. It runs no bootloader here.

## The chip

- `millis()`, `delay()` and the timers use simulated time. `delay(1000)` takes `step 1s`. The sketch starts about 66 ms after t = 0, once the fuses' reset delay ends. Step past that before a first `expect`.
- On a Nano or an Uno, pressing the reset button, such as `@nano.sw_reset`, runs Optiboot's wait for an upload. L flashes three times and the sketch starts again about 1.5 s after the release. A byte on RX during that wait ends the run with `chip.unsupported_setting`. On a Pro Mini the sketch starts again about 70 ms after the release.
- `orbe open` starts a fresh chip with EEPROM erased to 0xFF, while a reset or power cut inside a session keeps EEPROM.
- D0 to D13 and A0 to A5 take `INPUT`, `INPUT_PULLUP` and `OUTPUT`. ADC6 and ADC7 are analog only, as A6 and A7 on a board that brings them out.
- These run. The 10-bit ADC, with the temperature sensor as channel 8. PWM on D3, D5, D6, D9, D10 and D11. I2C master on A4 (SDA) and A5 (SCL). SPI on D10 to D13. UART0 on D0 and D1. INT0 on D2, INT1 on D3, and a pin change interrupt on D0 to D13 and A0 to A5.
- An undriven input keeps its last level. Once the sketch has read it and it has floated for 50 ms without a break, `step` warns `chip.floating_input` and names the pin. A sketch that takes in a whole port, such as `byte b = PIND;`, reads every `INPUT` pin on it.
- After `Serial.begin(115200)` and `Serial.println("ready")`, `expect serial contains "ready"` passes. Each byte arrives when its stop bit ends. `Serial.read()` never gets a byte.
- A pin is rated 40 mA, and VCC and GND 200 mA, each as a 10 ms RMS. The output stage is about 25 ohm from its rail, so a pin's voltage droops past 20 mA.
- `SPI.transfer` returns what MISO (D12) reads. GND returns 0, 5V returns 255, and MOSI (D11) returns the byte sent.
- The temperature sensor reads `world` temperature. Set `ADMUX = 0xC8`, start a conversion and read `ADC`.
- An unmodelled setting stops the run with `error[chip.unsupported_setting]` and names the peripheral. Earlier rows stand. These stop it. `ACSR` while the comparator is on, other than `ACSR |= _BV(ACD)` to turn it off. Timer2 on a 32 kHz crystal (`ASSR`). `SPMCSR`. `IVSEL`. A synchronous or reserved USART mode. A reserved ADC reference, channel or sleep mode. A flash word that is no instruction. `Wire.begin(address)`, an I2C slave, which the error names `TWI slave`.
- `Wire.begin()` with no address is a master and runs. A write to `OSCCAL`, or an I2C clock below about 18 kHz, warns once and the run goes on.
