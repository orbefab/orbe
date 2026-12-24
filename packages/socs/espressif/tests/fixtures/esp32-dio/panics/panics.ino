// Fails in one way after another and prints the reason it finds after each restart, so the serial
// port holds the text each failure ends with. The step lives in RTC memory.
#include <esp_system.h>
#include <nvs.h>
#include <stdexcept>
#include <string.h>

RTC_NOINIT_ATTR uint32_t step;

volatile uint32_t words[3] = {0x01020304, 0x05060708, 0};

void __attribute__((noinline)) overrun() {
  volatile char small[8];
  for (int i = 0; i < 12; i++) small[i] = i;
}

void setup() {
  Serial.begin(115200);
  if (esp_reset_reason() == ESP_RST_POWERON) step = 0;
  Serial.printf("step %lu after reason %d\n", (unsigned long)step, esp_reset_reason());
  // The chip loads a word at an odd address by itself.
  uint32_t odd = *(volatile uint32_t *)((uintptr_t)words + 1);
  Serial.printf("odd word %08lx\n", (unsigned long)odd);
  try {
    throw std::runtime_error("caught");
  } catch (const std::exception &e) {
    Serial.println(e.what());
  }
  Serial.flush();
  switch (step++) {
    case 0: asm volatile("ill");
    case 1: Serial.println(*(volatile int *)0x10);
    case 2: ((void (*volatile)())words[2])();
    case 3: assert(step == 0);
    case 4: ESP_ERROR_CHECK(ESP_ERR_NVS_NOT_FOUND);
    case 5: { void *p = malloc(16); free(p); free(p); }
    case 6: { char *p = (char *)malloc(16); memset(p, 0x55, 20); free(p); }
    case 7: overrun(); break;
    case 8: throw std::runtime_error("nobody catches this");
    case 9: {
      SemaphoreHandle_t m = xSemaphoreCreateMutex();
      xSemaphoreTake(m, 0);
      auto thief = [](void *m) { xSemaphoreGive((SemaphoreHandle_t)m); vTaskDelete(NULL); };
      xTaskCreatePinnedToCore(thief, "thief", 4096, m, 5, NULL, 1);
      break;
    }
    case 10: asm volatile("break 1, 15");
    case 11: Serial.println("done"); Serial.flush(); ESP.restart();
    // QEMU lets the first two pass and has its own answers for the others.
    case 12: Serial.println(*(volatile uint8_t *)0x40080001);  // a byte of IRAM, which takes only words
    case 13: *(volatile uint8_t *)0x40080001 = 1; break;
    case 14: *(volatile int *)0x3f400000 = 1; break;           // the read-only data in flash
    case 15: Serial.println("end");
  }
}

void loop() {
  delay(1000);
}
