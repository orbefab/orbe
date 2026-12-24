// Writes, reads and scans with Wire, a device at 0x50 with 256 bytes of memory on its pins.
#include <Wire.h>

void scan() {
  Serial.print("scan:");
  for (int address = 1; address < 127; address++) {
    Wire.beginTransmission(address);
    if (Wire.endTransmission() == 0) Serial.printf(" %02x", address);
  }
  Serial.println();
}

int write(int address, int at, int count) {
  Wire.beginTransmission(address);
  Wire.write(at);
  for (int i = 0; i < count; i++) Wire.write((i * 7 + at) & 0xff);
  return Wire.endTransmission();
}

void read(const char *how, int at, int count) {
  Wire.beginTransmission(0x50);
  Wire.write(at);
  if (how[0] == 'r') Wire.endTransmission(false);
  else Wire.endTransmission();
  int got = Wire.requestFrom(0x50, count);
  int right = 0;
  for (int i = 0; Wire.available(); i++) right += Wire.read() == ((i * 7 + at) & 0xff);
  Serial.printf("%s: %d bytes, %d right\n", how, got, right);
}

void setup() {
  Serial.begin(115200);
  Wire.begin();
  Serial.printf("%lu Hz\n", Wire.getClock());
  scan();
  Serial.printf("wrote %d\n", write(0x50, 16, 4));
  read("stop", 16, 4);
  read("repeated start", 16, 4);
  Wire.setClock(400000);
  Serial.printf("wrote %d\n", write(0x50, 100, 100));
  read("repeated start", 100, 100);
  read("stop", 100, 1);
  Serial.printf("missing: %d %d", write(0x51, 0, 1), write(0x51, 0, 60));
  Serial.printf(", read %d\n", Wire.requestFrom(0x51, 4));
  read("still there", 100, 31);
  Wire.setClock(250000);
  read("between", 100, 33);
  Serial.println("done");
}

void loop() {}
