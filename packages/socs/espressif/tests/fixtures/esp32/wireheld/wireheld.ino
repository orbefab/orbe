// Writes to a device that holds SCL low for 100 us times the byte it gets, and then to a bus with
// SDA stuck low and one with SCL stuck low.
#include <Wire.h>

void put(const char *what, TwoWire &wire, int value) {
  unsigned long from = micros();
  wire.beginTransmission(0x50);
  wire.write(value);
  int error = wire.endTransmission();
  unsigned long took = micros() - from;
  Serial.printf("%s: %d in %lu us\n", what, error, took);
}

void setup() {
  Serial.begin(115200);
  Wire.begin(21, 22);
  put("not held", Wire, 0);
  put("held 100 us", Wire, 1);
  put("held 1 ms", Wire, 10);
  put("held 5 ms", Wire, 50);
  delay(10);
  put("let go", Wire, 1);
  Wire1.begin(25, 26);
  put("SDA low", Wire1, 1);
  put("SDA low", Wire1, 1);
  Wire1.end();
  Wire1.begin(32, 33);
  put("SCL low", Wire1, 1);
  put("SCL low", Wire1, 1);
  Serial.println("done");
}

void loop() {}
