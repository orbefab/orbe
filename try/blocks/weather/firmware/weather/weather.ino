// A weather house. The servo's arm points at how warm it is, the RGB LED says how damp the air is,
// from orange over green to blue, and the red LED lights when the air pressure is low.
#include <Servo.h>
#include <Wire.h>
#include <avr/sleep.h>

const uint8_t RED = 9, GREEN = 10, BLUE = 11, RAIN = 3, ARM = 6;
const uint8_t BME = 0x76;
Servo arm;

// The sensor's own trimming, out of its memory.
uint16_t t1, p1;
int16_t t2, t3, p[10], h2, h4, h5;
uint8_t h1, h3;
int8_t h6;

void put(uint8_t reg, uint8_t value) {
  Wire.beginTransmission(BME);
  Wire.write(reg);
  Wire.write(value);
  Wire.endTransmission();
}
void ask(uint8_t reg, uint8_t count) {
  Wire.beginTransmission(BME);
  Wire.write(reg);
  Wire.endTransmission(false);
  Wire.requestFrom(BME, count);
}
uint16_t word16() {
  const uint8_t low = Wire.read();
  return low | (uint16_t)Wire.read() << 8;
}

void setup() {
  Serial.begin(115200);
  pinMode(RED, OUTPUT);
  pinMode(GREEN, OUTPUT);
  pinMode(BLUE, OUTPUT);
  pinMode(RAIN, OUTPUT);
  arm.attach(ARM);
  arm.write(90);
  Wire.begin();
  // The module holds both lines at 3.3 V by itself, and the Nano's own pull-ups go to 5 V.
  digitalWrite(SDA, LOW);
  digitalWrite(SCL, LOW);
  ask(0x88, 26);
  t1 = word16(), t2 = word16(), t3 = word16(), p1 = word16();
  for (uint8_t k = 2; k < 10; k += 1) p[k] = word16();
  Wire.read();
  h1 = Wire.read();
  ask(0xE1, 7);
  h2 = word16(), h3 = Wire.read();
  const int8_t e4 = Wire.read();
  const uint8_t e5 = Wire.read();
  const int8_t e6 = Wire.read();
  h4 = e4 * 16 | (e5 & 15), h5 = e6 * 16 | e5 >> 4, h6 = Wire.read();
  put(0xF2, 1);     // humidity once
  put(0xF4, 0x27);  // temperature and pressure once, over and over
}

void loop() {
  static unsigned long last = 0, said = 0;
  while (millis() - last < 100) sleep_mode();
  last = millis();

  ask(0xF7, 8);
  uint32_t raw[2];
  for (uint32_t& each : raw) {
    each = (uint32_t)Wire.read() << 12;
    each |= (uint16_t)Wire.read() << 4;
    each |= Wire.read() >> 4;
  }
  uint16_t wet = Wire.read() << 8;
  wet |= Wire.read();

  // The sums of the BME280's data sheet, section 4.2.3 and appendix 8.1, in floats.
  const float a = (raw[1] / 16384.0 - t1 / 1024.0) * t2;
  const float b = raw[1] / 131072.0 - t1 / 8192.0;
  const float fine = a + b * b * t3;
  const float warm = fine / 5120.0;
  float x = fine / 2 - 64000.0;
  float y = x * x * p[6] / 32768.0 + x * p[5] * 2.0;
  y = y / 4 + p[4] * 65536.0;
  x = (1 + (p[3] * x * x / 524288.0 + p[2] * x) / 524288.0 / 32768.0) * p1;
  float air = (1048576.0 - raw[0] - y / 4096.0) * 6250.0 / x;
  air += (p[9] * air * air / 2147483648.0 + air * p[8] / 32768.0 + p[7]) / 16.0;
  float damp = fine - 76800.0;
  damp = (wet - (h4 * 64.0 + h5 / 16384.0 * damp)) * (h2 / 65536.0 * (1 + h6 / 67108864.0 * damp * (1 + h3 / 67108864.0 * damp)));
  damp = constrain(damp * (1 - h1 * damp / 524288.0), 0, 100);

  arm.write(constrain(map(warm * 10, -100, 400, 170, 10), 10, 170));
  const uint8_t to = damp * 2.55;
  analogWrite(RED, to < 128 ? 200 - to * 1.5 : 0);
  analogWrite(GREEN, to < 128 ? 20 + to : 275 - to);
  analogWrite(BLUE, to < 128 ? 0 : (to - 128) * 2);
  digitalWrite(RAIN, air < 100000);

  if (last - said >= 500) {
    said = last;
    Serial.print(warm, 1);
    Serial.print(F(" C  "));
    Serial.print(damp, 0);
    Serial.print(F(" %RH  "));
    Serial.print(air, 0);
    Serial.println(air < 100000 ? F(" Pa, rain is coming") : F(" Pa"));
  }
}
