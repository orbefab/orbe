// Reads a GY-521 (MPU-6050) at I2C address 0x68 with Wire alone, and prints its three
// accelerations, three rotation rates and temperature every 200 ms.
#include <Wire.h>

const uint8_t MPU = 0x68;
const uint8_t PWR_MGMT_1 = 0x6B;
const uint8_t ACCEL_XOUT_H = 0x3B;

void setup() {
  Serial.begin(115200);
  Wire.begin();
  // The MPU-6050 powers up asleep. Clearing PWR_MGMT_1 wakes it on its internal clock, at the
  // default ranges of +-2 g (16384 counts per g) and +-250 deg/s (131 counts per deg/s).
  Wire.beginTransmission(MPU);
  Wire.write(PWR_MGMT_1);
  Wire.write(0);
  Wire.endTransmission();
}

void loop() {
  // One burst of 14 bytes from ACCEL_XOUT_H reads every axis from the same sample.
  Wire.beginTransmission(MPU);
  Wire.write(ACCEL_XOUT_H);
  Wire.endTransmission(false);
  Wire.requestFrom(MPU, (uint8_t)14);
  int16_t raw[7];
  for (uint8_t i = 0; i < 7; i++) {
    uint8_t high = Wire.read();
    uint8_t low = Wire.read();
    raw[i] = (int16_t)((high << 8) | low);
  }
  Serial.print("ax=");
  Serial.print(raw[0] / 16384.0, 2);
  Serial.print(" ay=");
  Serial.print(raw[1] / 16384.0, 2);
  Serial.print(" az=");
  Serial.print(raw[2] / 16384.0, 2);
  Serial.print(" g gx=");
  Serial.print(raw[4] / 131.0, 1);
  Serial.print(" gy=");
  Serial.print(raw[5] / 131.0, 1);
  Serial.print(" gz=");
  Serial.print(raw[6] / 131.0, 1);
  Serial.print(" deg/s t=");
  Serial.print(raw[3] / 340.0 + 36.53, 2);
  Serial.println(" C");
  delay(200);
}
