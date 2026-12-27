// A desk lamp. A hand above the HC-SR04 sets how bright it is, and held still for a second it
// stays. The knob sets the colour and the button the mode: colour, white to read by, or a candle.
// In a bright room the lamp stays off, and knocked over it goes off until it stands again.
#include <Adafruit_NeoPixel.h>
#include <Wire.h>
#include <avr/sleep.h>

const uint8_t TRIG = 9, ECHO = 8, MODE = 2, RING = 6, KNOB = A0, ROOM = A1;
const uint8_t MPU = 0x68;
const float NEAR = 5, FAR = 35;  // cm, darkest and brightest
const int BRIGHT = 640;          // the light sensor at about 500 lx
Adafruit_NeoPixel ring(16, RING, NEO_GRB + NEO_KHZ800);

enum { COLOUR, WHITE, CANDLE };
uint8_t mode = COLOUR;
uint8_t level = 60;  // percent
bool kept = true, was = false, up = true, day = false;
float at = 0;
unsigned long since = 0, said = 0, last = 0, looked = 0;

float distance() {
  digitalWrite(TRIG, HIGH);
  delayMicroseconds(10);
  digitalWrite(TRIG, LOW);
  const unsigned long us = pulseIn(ECHO, HIGH, 3500);  // up to 60 cm
  return us == 0 ? 400 : us * 0.01715;
}

// How much of the pull goes straight through the lamp's foot, in g.
float upright() {
  Wire.beginTransmission(MPU);
  Wire.write(0x3F);  // ACCEL_ZOUT
  Wire.endTransmission(false);
  Wire.requestFrom(MPU, (uint8_t)2);
  const uint8_t high = Wire.read();
  return (int16_t)((high << 8) | Wire.read()) / 16384.0;
}

int measure(uint8_t pin) {
  // With the converter on, each sleep would start a measurement.
  ADCSRA |= _BV(ADEN);
  const int value = analogRead(pin);
  ADCSRA &= ~_BV(ADEN);
  return value;
}

void setup() {
  ADCSRA &= ~_BV(ADEN);  // on, the first sleep would measure against the open AREF pin
  Serial.begin(115200);
  pinMode(TRIG, OUTPUT);
  pinMode(MODE, INPUT_PULLUP);
  ring.begin();
  Wire.begin();
  Wire.beginTransmission(MPU);
  Wire.write(0x6B);  // PWR_MGMT_1, it powers up asleep
  Wire.write(0);
  Wire.endTransmission();
}

void loop() {
  // The clock's interrupt wakes it each millisecond.
  while (millis() - last < 50) sleep_mode();
  const unsigned long now = last = millis();

  const bool down = digitalRead(MODE) == LOW;
  if (down && !was) mode = (mode + 1) % 3;
  was = down;

  const float cm = distance();
  if (cm > FAR + 8) kept = false, since = now;  // the hand is gone, and the level stays
  else if (!kept) {
    if (abs(cm - at) > 0.7) at = cm, since = now;
    level = constrain((cm - NEAR) / (FAR - NEAR) * 100, 2, 100);
    if (now - since > 1000) kept = true;  // held still for a second
  }

  static int knob = 0;
  if (now - looked >= 100) {
    looked = now;
    knob = measure(KNOB);
    const int light = measure(ROOM);
    if (light > BRIGHT + 15) day = true;
    if (light < BRIGHT - 15) day = false;
    const float g = upright();
    if (g < 0.6) up = false;
    if (g > 0.8) up = true;
  }

  const bool on = up && !day;
  uint32_t colour = 0;
  if (on) {
    uint8_t v = 4 + level * 1.6;
    if (mode == CANDLE) v = v * (uint16_t)(60 + (now / 200 * 37) % 41) / 100;
    if (mode == WHITE) colour = ring.Color(v, v * 0.85, v * 0.65);
    else if (mode == CANDLE) colour = ring.Color(v, v * 0.35, v * 0.04);
    else colour = ring.ColorHSV(knob * 64U, 255, v);
  }
  static uint32_t lit = 1;
  static unsigned long lamp = 0;
  if (colour != lit && now - lamp >= 100) {
    lamp = now;
    ring.fill(lit = colour);
    ring.show();
  }

  if (now - said >= 500) {
    said = now;
    Serial.print(up ? day ? F("off, the room is bright") : mode == COLOUR ? F("colour ") : mode == WHITE ? F("white ") : F("candle ") : F("off, it fell over"));
    if (on) { Serial.print(level); Serial.print(kept ? F("% kept") : F("%")); }
    Serial.println();
  }
}
