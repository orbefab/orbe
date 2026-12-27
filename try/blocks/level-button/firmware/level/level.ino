// A marble on a tray. A GY-521 (MPU-6050) feels which way is down, and the marble on the 8 x 8 LED
// matrix rolls that way. Roll it onto the blinking hole and the next hole opens.
#include <SPI.h>
#include <Wire.h>
#include <avr/sleep.h>

const uint8_t MPU = 0x68, PWR_MGMT_1 = 0x6B, ACCEL_XOUT_H = 0x3B;
const uint8_t LOAD = 10, AGAIN = 4;

// The marble and the hole are 2 x 2 LEDs, so each stands at 0 to 6, from the left and the back.
const uint8_t HOLES[][2] = { { 5, 4 }, { 0, 0 }, { 5, 0 }, { 1, 5 }, { 3, 2 }, { 6, 6 } };
float x = 1, y = 3, vx = 0, vy = 0;
uint8_t hole = 0;
uint8_t shown[8];
unsigned long last = 0, said = 0, won = 0;

void put(uint8_t address, uint8_t value) {
  digitalWrite(LOAD, LOW);
  SPI.transfer(address);
  SPI.transfer(value);
  digitalWrite(LOAD, HIGH);
}

// The matrix lies turned: its rows run from the left to the right, and bit 0 of each is at the back.
void show(const uint8_t *picture) {
  for (uint8_t i = 0; i < 8; i++) {
    if (picture[i] == shown[i]) continue;
    shown[i] = picture[i];
    put(1 + i, picture[i]);
  }
}

// Reads the first `count` words of the sensor, from the pull along x.
void feel(int16_t *raw, uint8_t count) {
  Wire.beginTransmission(MPU);
  Wire.write(ACCEL_XOUT_H);
  Wire.endTransmission(false);
  Wire.requestFrom(MPU, (uint8_t)(2 * count));
  for (uint8_t i = 0; i < count; i++) {
    const uint8_t high = Wire.read();
    raw[i] = (int16_t)((high << 8) | Wire.read());
  }
}

void setup() {
  Serial.begin(115200);
  ADCSRA = 0;  // with the converter on, each sleep would start a measurement
  digitalWrite(LOAD, HIGH);
  pinMode(LOAD, OUTPUT);
  pinMode(AGAIN, INPUT_PULLUP);
  SPI.begin();
  put(0x0F, 0);  // no display test
  put(0x09, 0);  // plain segments
  put(0x0B, 7);  // all eight rows
  put(0x0A, 9);  // brightness
  for (uint8_t i = 1; i <= 8; i++) put(i, 0);
  put(0x0C, 1);  // on

  // The MPU-6050 powers up asleep. Clearing PWR_MGMT_1 wakes it.
  Wire.begin();
  Wire.beginTransmission(MPU);
  Wire.write(PWR_MGMT_1);
  Wire.write(0);
  Wire.endTransmission();
  last = millis();
}

void loop() {
  // The clock's interrupt wakes it each millisecond.
  while (millis() - last < 30) sleep_mode();
  const unsigned long now = millis();
  const float dt = min((now - last) / 1000.0, 0.1);
  last = now;

  // The button puts the marble back where it began.
  if (digitalRead(AGAIN) == LOW) { x = 1; y = 3; vx = vy = 0; hole = 0; }

  // The pull alone moves the marble. The temperature and the turn come after it, for the serial line.
  const bool say = now - said >= 400;
  int16_t raw[7];
  feel(raw, say ? 7 : 3);

  // The sensor feels the bench push up, so the marble runs the other way.
  vx += (raw[0] / -16384.0 * 45 - vx * 1.8) * dt;
  vy += (raw[1] / 16384.0 * 45 - vy * 1.8) * dt;
  x += vx * dt;
  y += vy * dt;
  if (x < 0) { x = 0; vx *= -0.35; }
  if (x > 6) { x = 6; vx *= -0.35; }
  if (y < 0) { y = 0; vy *= -0.35; }
  if (y > 6) { y = 6; vy *= -0.35; }

  const uint8_t mx = x + 0.5, my = y + 0.5;
  if (mx == HOLES[hole][0] && my == HOLES[hole][1]) {
    hole = (hole + 1) % 6;
    won = now;
    vx = vy = 0;
  }

  uint8_t picture[8] = { 0 };
  const unsigned long since = now - won;
  if (won != 0 && since < 360) {
    // A ring runs out from the marble.
    const int8_t r = since / 60;
    for (int8_t i = 0; i < 8; i++)
      for (int8_t k = 0; k < 8; k++) {
        const int8_t di = i < mx ? mx - i : i > mx + 1 ? i - mx - 1 : 0, dk = k < my ? my - k : k > my + 1 ? k - my - 1 : 0;
        if (max(di, dk) == r) picture[i] |= 1 << k;
      }
  } else if (now % 400 < 200) {
    picture[HOLES[hole][0]] |= 3 << HOLES[hole][1];
    picture[HOLES[hole][0] + 1] |= 3 << HOLES[hole][1];
  }
  picture[mx] |= 3 << my;
  picture[mx + 1] |= 3 << my;
  show(picture);

  if (say) {
    said = now;
    Serial.print(F("a "));
    for (uint8_t i = 0; i < 3; i++) { Serial.print(raw[i] / 16384.0, 3); Serial.print(' '); }
    Serial.print(F("g "));
    for (uint8_t i = 4; i < 7; i++) { Serial.print(raw[i] / 131.0, 0); Serial.print(' '); }
    Serial.println();
  }
}
