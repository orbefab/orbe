// Crashes in a different way on each of its first four starts, restarts itself on the fifth,
// writes past the end of a heap block on the sixth, and stays up from the seventh on. RTC memory
// keeps the count through each restart.

#include <esp_system.h>

RTC_NOINIT_ATTR uint32_t magic;
RTC_NOINIT_ATTR uint32_t starts;

volatile int zero = 0;
int *volatile nowhere = nullptr;

int fill(int depth) {
  volatile char frame[128];
  for (char &byte : (char(&)[128])frame) byte = depth;
  return fill(depth + 1) + frame[depth & 127];
}

void small(void *) {
  Serial.println(fill(0));
}

void setup() {
  if (magic != 0x0be0c4a5) {
    magic = 0x0be0c4a5;
    starts = 0;
  }
  starts++;
  Serial.begin(115200);
  Serial.printf("start %u, reason %d\n", (unsigned)starts, (int)esp_reset_reason());
  Serial.flush();
  switch (starts) {
    case 1:
      Serial.println(*nowhere);
      break;
    case 2:
      Serial.println(7 / zero);
      break;
    case 3:
      abort();
    case 4:
      xTaskCreate(small, "small", 2048, nullptr, 5, nullptr);
      delay(100);
      break;
    case 5:
      ESP.restart();
      break;
    case 6: {
      char *block = (char *)malloc(16);
      memset(block, 'x', 32);
      free(block);
      break;
    }
  }
  Serial.println("up");
}

void loop() {
  delay(100);
}
