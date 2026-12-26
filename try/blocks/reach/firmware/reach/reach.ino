// A distance bar. The HC-SR04 measures how far away the thing in front of it stands, and the
// NeoPixel stick fills up as it comes closer. The knob sets how far the bar looks, 5 to 35 cm.
// The first button freezes the bar until its next press, and the second changes the colours. The
// red LED lights under 8 cm.
#include <Adafruit_NeoPixel.h>
#include <avr/sleep.h>

const uint8_t TRIG = 9, ECHO = 10, HOLD = 2, COLOURS = 3, STICK = A2, KNOB = A0, STOP = 13;
Adafruit_NeoPixel stick(8, STICK, NEO_GRB + NEO_KHZ800);
float cm = 400;
uint8_t palette = 0;
bool was = false, froze = false, frozen = false;
unsigned long said = 0;

void setup() {
  Serial.begin(115200);
  pinMode(TRIG, OUTPUT);
  pinMode(ECHO, INPUT);
  pinMode(HOLD, INPUT_PULLUP);
  pinMode(COLOURS, INPUT_PULLUP);
  pinMode(STOP, OUTPUT);
  stick.begin();
  stick.setBrightness(110);
  stick.show();
}

uint32_t colour(uint8_t k) {
  if (palette == 1) return stick.ColorHSV(32000 + 3200 * k);
  if (palette == 2) return stick.Color(255, 255, 255);
  return k < 4 ? stick.Color(0, 255, 40) : k < 6 ? stick.Color(255, 170, 0) : stick.Color(255, 0, 0);
}

void loop() {
  bool down = digitalRead(COLOURS) == LOW;
  if (down && !was) palette = (palette + 1) % 3;
  was = down;
  bool freeze = digitalRead(HOLD) == LOW;
  if (freeze && !froze) frozen = !frozen;
  froze = freeze;
  if (!frozen) {
    digitalWrite(TRIG, HIGH);
    delayMicroseconds(10);
    digitalWrite(TRIG, LOW);
    unsigned long us = pulseIn(ECHO, HIGH, 12000UL);
    cm = us == 0 ? 400 : us * 0.01715;
  }
  // With the converter on, each sleep would start a measurement.
  ADCSRA |= _BV(ADEN);
  float reach = 5 + analogRead(KNOB) * 30.0 / 1023;
  ADCSRA &= ~_BV(ADEN);
  int lit = cm >= reach ? 0 : constrain((int)((reach - cm) / (reach - 4) * 8 + 1), 1, 8);
  // The stick keeps its colours, so it only hears of a change.
  static int shown = -1;
  int now = lit + 10 * palette;
  if (now != shown) {
    for (uint8_t k = 0; k < 8; k++) stick.setPixelColor(k, k < lit ? colour(k) : 0);
    stick.show();
    shown = now;
  }
  digitalWrite(STOP, cm < 8 ? HIGH : LOW);
  if (millis() - said >= 200) {
    said = millis();
    if (cm >= 400) Serial.println(F("nothing there"));
    else { Serial.print(cm, 1); Serial.print(F(" cm of ")); Serial.println(reach, 0); }
  }
  // The clock's interrupt wakes it each millisecond.
  static unsigned long last = 0;
  while (millis() - last < 40) sleep_mode();
  last = millis();
}
