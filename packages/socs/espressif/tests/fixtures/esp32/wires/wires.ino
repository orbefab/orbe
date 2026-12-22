// Moves Wire to other pins and back, and runs Wire1 beside it, with a device at 0x50 on each.
#include <Wire.h>

int get(TwoWire &wire, int at) {
  wire.beginTransmission(0x50);
  wire.write(at);
  wire.endTransmission(false);
  return wire.requestFrom(0x50, 1) ? wire.read() : -1;
}

void put(TwoWire &wire, int at, int value) {
  wire.beginTransmission(0x50);
  wire.write(at);
  wire.write(value);
  Serial.printf("put %d\n", wire.endTransmission());
}

volatile int sum;

void other(void *) {
  for (int i = 0; i < 20; i++) sum = sum + get(Wire1, 1);
  sum = -sum;
  vTaskDelete(NULL);
}

void setup() {
  Serial.begin(115200);
  Wire.setPins(32, 33);
  Wire.begin();
  put(Wire, 1, 7);
  Wire.end();
  Wire.setPins(21, 22);
  Wire.begin();
  put(Wire, 1, 9);
  Serial.printf("on 21: %d\n", get(Wire, 1));
  Wire1.begin(25, 26, 400000);
  put(Wire1, 1, 11);
  Serial.printf("on 25: %d\n", get(Wire1, 1));

  // Both at once, one from each core.
  xTaskCreatePinnedToCore(other, "other", 4096, NULL, 1, NULL, 0);
  int mine = 0;
  for (int i = 0; i < 20; i++) mine += get(Wire, 1);
  while (sum >= 0) delay(1);
  Serial.printf("both: %d %d\n", mine, -sum);
  Wire.end();
  Wire.begin(32, 33);
  Serial.printf("on 32: %d\n", get(Wire, 1));
  Serial.println("done");
}

void loop() {}
