// Reads four strap pins (INPUT_PULLUP) to choose a sleep mode, as a battery project's setup()
// would: deep sleep with nothing set, light sleep with nothing set, deep sleep with a timer,
// deep sleep with an ext0 wake pin, staying awake in delay(), ext1 with an empty mask, GPIO wake
// with no pin chosen, and pin-less wake sources paired with another active source or a real pin.
#include <driver/gpio.h>
#include <esp_sleep.h>

static const int MODE0 = 13;
static const int MODE1 = 14;
static const int MODE2 = 18;
static const int MODE3 = 21;
static const gpio_num_t WAKE_PIN = GPIO_NUM_4;

void setup() {
  Serial.begin(115200);
  pinMode(MODE0, INPUT_PULLUP);
  pinMode(MODE1, INPUT_PULLUP);
  pinMode(MODE2, INPUT_PULLUP);
  pinMode(MODE3, INPUT_PULLUP);
  pinMode(WAKE_PIN, INPUT_PULLDOWN);
  delay(5);

  int mode = (digitalRead(MODE0) == LOW ? 1 : 0)
           | (digitalRead(MODE1) == LOW ? 2 : 0)
           | (digitalRead(MODE2) == LOW ? 4 : 0)
           | (digitalRead(MODE3) == LOW ? 8 : 0);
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
    case 5:
      esp_sleep_enable_ext1_wakeup(0, ESP_EXT1_WAKEUP_ANY_HIGH);
      esp_deep_sleep_start();
      break;
    case 6:
      esp_sleep_enable_gpio_wakeup();
      esp_light_sleep_start();
      break;
    case 7:
      esp_sleep_enable_ext1_wakeup(0, ESP_EXT1_WAKEUP_ANY_HIGH);
      esp_sleep_enable_timer_wakeup(60ULL * 1000000ULL);
      esp_deep_sleep_start();
      break;
    case 8:
      gpio_wakeup_enable(WAKE_PIN, GPIO_INTR_HIGH_LEVEL);
      esp_sleep_enable_gpio_wakeup();
      esp_light_sleep_start();
      break;
    case 9:
      esp_sleep_enable_gpio_wakeup();
      esp_sleep_enable_timer_wakeup(60ULL * 1000000ULL);
      esp_light_sleep_start();
      break;
  }
}

void loop() {
  delay(1000);
}
