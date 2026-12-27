#include <Wire.h>

// An MPU-6050 at 0x68 and one at 0x69 on Wire (I2C0: SDA GPIO8, SCL GPIO9), read in turn, and a
// BME280 at 0x76 on Wire1 (I2C1: SDA GPIO10, SCL GPIO11), read at the same time from the other
// core. Each read prints its error, how many bytes came and a sum of them.
static void report(TwoWire &bus, uint8_t address, uint8_t reg, uint8_t count) {
  bus.beginTransmission(address);
  bus.write(reg);
  uint8_t err = bus.endTransmission(false);
  size_t got = bus.requestFrom(address, count);
  uint32_t sum = 0;
  while (bus.available()) {
    sum = sum * 31 + bus.read();
  }
  Serial.printf("%02x %u %u %08lx\n", address, err, (unsigned)got, (unsigned long)sum);
}

static void other(void *) {
  for (;;) {
    report(Wire1, 0x76, 0x88, 24);
    delayMicroseconds(200);
  }
}

void setup() {
  Serial.begin(921600);
  Wire.begin(8, 9);
  Wire.setTimeOut(8);
  Wire1.begin(10, 11);
  Wire1.setTimeOut(8);
  xTaskCreatePinnedToCore(other, "other", 4096, nullptr, 1, nullptr, 0);
}

void loop() {
  report(Wire, 0x68, 0x75, 1);
  report(Wire, 0x69, 0x75, 1);
  delayMicroseconds(300);
}
