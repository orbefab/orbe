// A light for a cupboard, on batteries. The motion sensor on D12 sees the door open or a hand
// reach in, three white LEDs fade up, and they fade out when the sensor lets go. Between visits
// the chip sleeps, and the sensor's pin wakes it.
#include <avr/sleep.h>

const uint8_t SENSOR = 12;
const uint8_t LIGHTS[] = {9, 6, 5};  // pins that can dim
const uint8_t FULL = 255;

// The wake-up needs an interrupt, and the interrupt has nothing else to do.
EMPTY_INTERRUPT(PCINT0_vect);

void light(uint8_t level) {
  for (uint8_t pin : LIGHTS) {
    analogWrite(pin, level);
  }
}

void sleepUntilMotion() {
  set_sleep_mode(SLEEP_MODE_PWR_DOWN);
  noInterrupts();
  if (digitalRead(SENSOR) == LOW) {
    sleep_enable();
    interrupts();  // the next instruction still runs first, so no motion slips between
    sleep_cpu();
    sleep_disable();
  }
  interrupts();
}

void setup() {
  pinMode(SENSOR, INPUT);
  for (uint8_t pin : LIGHTS) {
    pinMode(pin, OUTPUT);
  }
  ADCSRA = 0;  // the sketch measures nothing, so the converter need not draw from the batteries
  // Any change on D12 is a pin-change interrupt, which also works in the deepest sleep.
  *digitalPinToPCMSK(SENSOR) |= bit(digitalPinToPCMSKbit(SENSOR));
  *digitalPinToPCICR(SENSOR) |= bit(digitalPinToPCICRbit(SENSOR));
}

void loop() {
  sleepUntilMotion();
  if (digitalRead(SENSOR) == LOW) {
    return;
  }
  for (uint8_t level = 0; level < FULL; level += 5) {
    light(level);
    delay(10);
  }
  light(FULL);
  while (digitalRead(SENSOR) == HIGH) {
    delay(20);
  }
  for (uint8_t level = FULL; level > 0; level -= 5) {
    light(level);
    delay(20);
  }
  light(0);
}
