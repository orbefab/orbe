// Says at each start why it started, then sleeps in the next way of its list.
#include <driver/gpio.h>
#include <driver/rtc_io.h>
#include <esp_sleep.h>
#include <esp_system.h>
#include <esp_wake_stub.h>
#include <sys/time.h>

RTC_DATA_ATTR int boots;
RTC_DATA_ATTR int stubs;
int starts;

// Sleeps twice more before it lets the app start.
void RTC_IRAM_ATTR stub() {
  if (++stubs < 3) {
    esp_wake_stub_set_wakeup_time(50000);
    esp_wake_stub_sleep(stub);
  }
  esp_default_wake_deep_sleep();
}

unsigned long ms() {
  timeval now;
  gettimeofday(&now, NULL);
  return now.tv_sec * 1000UL + now.tv_usec / 1000;
}

// Holds a wake pin before the sleep is set up, as ESPHome does.
void holdInput(gpio_num_t pin) {
  pinMode(pin, INPUT);
  gpio_hold_en(pin);
}

// Drives two digital pins and two RTC pins high, and holds one of each.
void hold() {
  for (int pin : {38, 39, 7, 8}) {
    pinMode(pin, OUTPUT);
    digitalWrite(pin, HIGH);
  }
  gpio_hold_en(GPIO_NUM_38);
  gpio_hold_en(GPIO_NUM_7);
}

void letGo() {
  pinMode(38, OUTPUT);
  digitalWrite(38, LOW);
  gpio_hold_dis(GPIO_NUM_38);
  gpio_hold_dis(GPIO_NUM_7);
  gpio_deep_sleep_hold_dis();
}

// An RTC output, and an RTC pull-up, which need the RTC pins' power in a sleep.
void rtcPins() {
  rtc_gpio_init(GPIO_NUM_9);
  rtc_gpio_set_direction(GPIO_NUM_9, RTC_GPIO_MODE_OUTPUT_ONLY);
  rtc_gpio_set_level(GPIO_NUM_9, 1);
  rtc_gpio_init(GPIO_NUM_10);
  rtc_gpio_pulldown_dis(GPIO_NUM_10);
  rtc_gpio_pullup_en(GPIO_NUM_10);
  esp_sleep_pd_config(ESP_PD_DOMAIN_RTC_PERIPH, ESP_PD_OPTION_ON);
}

void setup() {
  Serial.begin(115200);
  Serial.printf("boot %d, start %d, reset %d, cause %d, ext1 %llx, stubs %d, up %lu ms, clock %lu ms\n", ++boots,
                ++starts, esp_reset_reason(), esp_sleep_get_wakeup_cause(), esp_sleep_get_ext1_wakeup_status(), stubs,
                millis(), ms());
  Serial.flush();
  const uint64_t ext1 = BIT64(5) | BIT64(6);
  switch (boots) {
    case 1: ESP.deepSleep(100000); break;
    case 2: esp_sleep_enable_ext0_wakeup(GPIO_NUM_4, 1); break;
    case 3:
      holdInput(GPIO_NUM_4);
      esp_sleep_enable_ext0_wakeup(GPIO_NUM_4, 0);
      rtc_gpio_pulldown_dis(GPIO_NUM_4);
      break;
    case 4: esp_sleep_enable_ext1_wakeup(ext1, ESP_EXT1_WAKEUP_ANY_HIGH); break;
    case 5:
      holdInput(GPIO_NUM_5);
      esp_sleep_enable_ext1_wakeup(ext1, ESP_EXT1_WAKEUP_ANY_LOW);
      break;
    case 6:
      hold();
      gpio_deep_sleep_hold_en();
      esp_deep_sleep(100000);
      break;
    case 7:
      letGo();
      delay(10);
      hold();
      esp_deep_sleep(100000);
      break;
    case 8:
      letGo();
      rtcPins();
      esp_deep_sleep(100000);
      break;
    case 9:
      esp_set_deep_sleep_wake_stub(stub);
      esp_deep_sleep(100000);
      break;
    case 10: esp_deep_sleep(3600000000ULL); break;
  }
  esp_deep_sleep_start();
}

void loop() {}
