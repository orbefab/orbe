// A boat watch. Four lights fill as water comes into the bilge, two turn from green to red as the bow
// comes near the quay, one says that the engine room is hot or freezing, and the last that the boat
// heels too far. At night the anchor light goes on.
#include <Adafruit_NeoPixel.h>
#include <Wire.h>
#include <avr/sleep.h>

const uint8_t BOW_TRIG = 9, BOW_ECHO = 10, BILGE_TRIG = 4, BILGE_ECHO = 5, ANCHOR = 3, STICK = A2;
const uint8_t WARM = A0, DAY = A1, MPU = 0x68;
Adafruit_NeoPixel stick(8, STICK, NEO_GRB + NEO_KHZ800);

float distance(uint8_t trig, uint8_t echo, unsigned long most) {
  digitalWrite(trig, HIGH);
  delayMicroseconds(10);
  digitalWrite(trig, LOW);
  const unsigned long us = pulseIn(echo, HIGH, most);
  return us == 0 ? 400 : us * 0.01715;
}

void setup() {
  Serial.begin(115200);
  pinMode(BOW_TRIG, OUTPUT);
  pinMode(BILGE_TRIG, OUTPUT);
  pinMode(ANCHOR, OUTPUT);
  stick.begin();
  Wire.begin();
  Wire.beginTransmission(MPU);
  Wire.write(0x6B);  // PWR_MGMT_1, it powers up asleep
  Wire.write(0);
  Wire.endTransmission();
}

void loop() {
  static unsigned long last = 0, said = 0;
  static uint8_t turn = 0;
  static float bow = 400, bilge = 400, warm = 20, heel = 0;
  static bool night = false;
  while (millis() - last < 50) sleep_mode();
  last = millis();

  // One thing at a time, so no echo waits for another.
  switch (turn++ % 3) {
    case 0: bow = distance(BOW_TRIG, BOW_ECHO, 9000); break;
    case 1: bilge = distance(BILGE_TRIG, BILGE_ECHO, 3000); break;
    default: {
      warm = analogRead(WARM) * 500.0 / 1024 - 50;
      const int light = analogRead(DAY);
      if (light < 330) night = true;
      if (light > 380) night = false;
      Wire.beginTransmission(MPU);
      Wire.write(0x3F);  // ACCEL_ZOUT
      Wire.endTransmission(false);
      Wire.requestFrom(MPU, (uint8_t)2);
      const uint8_t high = Wire.read();
      const float g = (int16_t)(high << 8 | Wire.read()) / 16384.0;
      heel = acos(constrain(g, -1, 1)) * RAD_TO_DEG;
    }
  }

  const uint8_t water = bilge > 30 ? 0 : bilge > 20 ? 1 : bilge > 13 ? 2 : bilge > 7 ? 3 : 4;
  uint32_t now[8];
  for (uint8_t k = 0; k < 4; k += 1) now[k] = k < water ? water == 4 ? stick.Color(90, 0, 0) : stick.Color(0, 30, 90) : 0;
  now[4] = now[5] = bow > 150 ? 0 : bow > 60 ? stick.Color(0, 70, 0) : bow > 20 ? stick.Color(80, 45, 0) : stick.Color(110, 0, 0);
  now[6] = warm > 45 ? stick.Color(110, 30, 0) : warm < 3 ? stick.Color(30, 60, 110) : 0;
  now[7] = heel > 25 ? stick.Color(110, 0, 0) : 0;
  bool other = false;
  for (uint8_t k = 0; k < 8; k += 1) {
    if (stick.getPixelColor(k) == now[k]) continue;
    stick.setPixelColor(k, now[k]);
    other = true;
  }
  if (other) stick.show();
  digitalWrite(ANCHOR, night);

  if (last - said >= 500) {
    said = last;
    Serial.print(F("water ")); Serial.print(water); Serial.print(F("/4  quay "));
    if (bow > 150) Serial.print(F("far")); else Serial.print(bow, 0), Serial.print(F(" cm"));
    Serial.print(F("  engine ")); Serial.print(warm, 0); Serial.print(F(" C  heel ")); Serial.print(heel, 0);
    Serial.println(night ? F("  night") : F("  day"));
  }
}
