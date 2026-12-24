// Restarts itself, then crashes in one way after another, and prints the reason it finds after
// each. The step lives in RTC memory.
#include <esp_system.h>

RTC_NOINIT_ATTR uint32_t step;

volatile int one = 1, zero = 0;
void (*volatile nothing)() = nullptr;

void recurse(volatile int depth) {
  volatile uint8_t frame[128];
  for (int i = 0; i < 128; i++) frame[i] = depth + i;
  if (depth < 100) recurse(depth + 1);
}

void deep(void *) {
  recurse(0);
  vTaskDelete(NULL);
}

void hog(void *) {
  while (true) {}
}

void setup() {
  Serial.begin(115200);
  if (esp_reset_reason() == ESP_RST_POWERON) step = 0;
  Serial.printf("step %lu after reason %d\n", (unsigned long)step, esp_reset_reason());
  Serial.flush();
  switch (step++) {
    case 0: ESP.restart();
    case 1: *(volatile int *)0 = 1;
    case 2: abort();
    case 3: Serial.println(one / zero);
    case 4: nothing();
    case 5: xTaskCreatePinnedToCore(deep, "deep", 1024, NULL, 2, NULL, 1); break;
    case 6: portDISABLE_INTERRUPTS(); while (true) {}
    // The idle task of CPU 0 never runs, which IDF's task watchdog looks for.
    case 7: xTaskCreatePinnedToCore(hog, "hog", 2048, NULL, 5, NULL, 0); break;
  }
}

void loop() {
  delay(1000);
}
