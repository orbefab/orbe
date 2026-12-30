// Reads three strap pins (INPUT_PULLUP) to choose a sleep mode, as a battery project's setup()
// would: deep sleep with nothing set, light sleep with nothing set, deep sleep with a timer,
// deep sleep with an ext0 wake pin, or staying awake in delay().
#include <esp_sleep.h>

static const int MODE0 = 13;
static const int MODE1 = 14;
static const int MODE2 = 18;
static const gpio_num_t WAKE_PIN = GPIO_NUM_4;

void setup() {
  Serial.begin(115200);
  pinMode(MODE0, INPUT_PULLUP);
  pinMode(MODE1, INPUT_PULLUP);
  pinMode(MODE2, INPUT_PULLUP);
  pinMode(WAKE_PIN, INPUT_PULLDOWN);
  delay(5);

  int mode = (digitalRead(MODE0) == LOW ? 1 : 0)
           | (digitalRead(MODE1) == LOW ? 2 : 0)
           | (digitalRead(MODE2) == LOW ? 4 : 0);
  Serial.printf("mode %d\n", mode);
  Serial.flush();

  switch (mode) {
    case 0:
      esp_deep_sleep_start();
      break;
    case 1:
      esp_light_sleep_start();
      break;
    case 2:
      esp_sleep_enable_timer_wakeup(60ULL * 1000000ULL);
      esp_deep_sleep_start();
      break;
    case 3:
      esp_sleep_enable_ext0_wakeup(WAKE_PIN, 1);
      esp_deep_sleep_start();
      break;
    case 4:
      break;
  }
}

void loop() {
  delay(1000);
}
