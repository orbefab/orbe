// Three uses of GPIO48, the pin of the RGB LED on many ESP32-S3 boards. A wire from GPIO15 to GND
// sends the LED one colour, bit by bit with plain pin writes. A wire from GPIO16 to GND clocks a
// MAX7219 with it over SPI, with GPIO47 as data and GPIO10 as CS. With neither, it blinks at 10 Hz.
#include <SPI.h>
#include "soc/gpio_struct.h"

static inline IRAM_ATTR void until(uint32_t cycle) {
  while ((int32_t)(ESP.getCycleCount() - cycle) < 0) {}
}

// Green 16, red 32, blue 8. A bit is 300 cycles of 240 MHz, 1.25 us, and high for 84 or 192.
void IRAM_ATTR colour() {
  const uint32_t bits = 0x102008;
  noInterrupts();
  uint32_t t = ESP.getCycleCount() + 100;
  until(t);
  for (int i = 23; i >= 0; i--) {
    GPIO.out1_w1ts.val = 1 << 16;
    until(t + (bits >> i & 1 ? 192 : 84));
    GPIO.out1_w1tc.val = 1 << 16;
    t += 300;
    until(t);
  }
  interrupts();
}

void put(uint8_t reg, uint8_t value) {
  digitalWrite(10, LOW);
  SPI.transfer(reg);
  SPI.transfer(value);
  digitalWrite(10, HIGH);
}

void matrix() {
  pinMode(10, OUTPUT);
  digitalWrite(10, HIGH);
  SPI.begin(48, -1, 47, -1);
  SPI.beginTransaction(SPISettings(1000000, MSBFIRST, SPI_MODE0));
  for (int row = 1; row <= 8; row++) put(row, 0);
  put(0x0F, 0);  // display test off
  put(0x0B, 7);  // all eight rows
  put(0x0C, 1);  // on
  put(1, 0xAA);
}

void setup() {
  Serial.begin(115200);
  pinMode(15, INPUT_PULLUP);
  pinMode(16, INPUT_PULLUP);
  if (digitalRead(16) == LOW) {
    matrix();
  } else {
    pinMode(48, OUTPUT);
    digitalWrite(48, LOW);
    delay(1);
    if (digitalRead(15) == LOW) colour();
  }
  Serial.println("done");
}

void loop() {
  if (digitalRead(15) == LOW || digitalRead(16) == LOW) return;
  digitalWrite(48, HIGH);
  delay(50);
  digitalWrite(48, LOW);
  delay(50);
}
