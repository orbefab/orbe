// An encoder with all four edges of a step on GPIO32 and GPIO33, and one with two on GPIO34 and
// GPIO35 that calls back at each count.
#include <ESP32Encoder.h>

volatile int calls = 0;
void counted(void *) { calls = calls + 1; }

ESP32Encoder full;
ESP32Encoder half(true, counted);

void setup() {
  Serial.begin(115200);
  ESP32Encoder::useInternalWeakPullResistors = puType::none;
  full.attachFullQuad(32, 33);
  half.attachHalfQuad(34, 35);
  full.setCount(1000);
  Serial.println("ready");
}

void loop() {
  delay(25);
  Serial.printf("full %lld, half %lld, %d calls\n", full.getCount(), half.getCount(), calls);
}
