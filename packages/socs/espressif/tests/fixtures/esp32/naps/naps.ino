// Says at each start why it started, then sleeps in the way each letter it hears names.
#include <driver/gpio.h>
#include <driver/rtc_io.h>
#include <driver/uart.h>
#include <esp_sleep.h>
#include <esp_system.h>
#include <sys/time.h>

RTC_DATA_ATTR int boots;
RTC_DATA_ATTR int stubs;
int starts;

void RTC_IRAM_ATTR stub() {
  esp_default_wake_deep_sleep();
  stubs++;
}

unsigned long ms() {
  timeval now;
  gettimeofday(&now, NULL);
  return now.tv_sec * 1000UL + now.tv_usec / 1000;
}

// Drives two digital pins and two RTC pins high, and holds one of each.
void hold() {
  for (int pin : {18, 19, 25, 26}) {
    pinMode(pin, OUTPUT);
    digitalWrite(pin, HIGH);
  }
  gpio_hold_en(GPIO_NUM_18);
  gpio_hold_en(GPIO_NUM_25);
}

void letGo() {
  pinMode(18, OUTPUT);
  digitalWrite(18, LOW);
  gpio_hold_dis(GPIO_NUM_18);
  gpio_hold_dis(GPIO_NUM_25);
  gpio_deep_sleep_hold_dis();
}

// An RTC output, and an RTC pull-up, which need the RTC pins' power in a sleep.
void rtcPins() {
  rtc_gpio_init(GPIO_NUM_27);
  rtc_gpio_set_direction(GPIO_NUM_27, RTC_GPIO_MODE_OUTPUT_ONLY);
  rtc_gpio_set_level(GPIO_NUM_27, 1);
  rtc_gpio_pulldown_dis(GPIO_NUM_32);
  rtc_gpio_pullup_en(GPIO_NUM_32);
  esp_sleep_pd_config(ESP_PD_DOMAIN_RTC_PERIPH, ESP_PD_OPTION_ON);
}

void light() {
  unsigned long before = millis(), clock = ms();
  Serial.println("light");
  Serial.flush();
  int slept = esp_light_sleep_start();
  Serial.printf("%d, cause %d, ext1 %llx, %lu ms, clock %lu ms\n", slept, esp_sleep_get_wakeup_cause(),
                esp_sleep_get_ext1_wakeup_status(), millis() - before, ms() - clock);
  esp_sleep_disable_wakeup_source(ESP_SLEEP_WAKEUP_ALL);
}

void setup() {
  Serial.begin(115200);
  Serial.printf("boot %d, start %d, reset %d, cause %d, ext1 %llx, stubs %d, clock %lu ms\n", ++boots, ++starts,
                esp_reset_reason(), esp_sleep_get_wakeup_cause(), esp_sleep_get_ext1_wakeup_status(), stubs, ms());
}

void loop() {
  int letter = Serial.read();
  switch (letter) {
    case 't': esp_deep_sleep(1000000); break;
    case 'T': ESP.deepSleep(3600000000ULL); break;
    case 's':
      esp_set_deep_sleep_wake_stub(stub);
      esp_deep_sleep(200000);
      break;
    case '0':
      esp_sleep_enable_ext0_wakeup(GPIO_NUM_33, 1);
      esp_deep_sleep_start();
      break;
    case 'a':
      esp_sleep_enable_ext1_wakeup(BIT64(33) | BIT64(4), ESP_EXT1_WAKEUP_ANY_HIGH);
      esp_deep_sleep_start();
      break;
    case 'l':
      esp_sleep_enable_ext1_wakeup(BIT64(33) | BIT64(4), ESP_EXT1_WAKEUP_ALL_LOW);
      esp_deep_sleep_start();
      break;
    case 'h':
      hold();
      gpio_deep_sleep_hold_en();
      esp_deep_sleep(200000);
      break;
    case 'o': hold(); esp_deep_sleep(200000); break;
    case 'H': letGo(); break;
    case 'r': rtcPins(); esp_deep_sleep(200000); break;
    case 'z': esp_deep_sleep_start(); break;
    case 'u': esp_sleep_enable_timer_wakeup(100000); esp_sleep_enable_ulp_wakeup(); esp_deep_sleep_start(); break;
    case 'L': esp_sleep_enable_timer_wakeup(500000); light(); break;
    case 'G':
      pinMode(4, INPUT);
      pinMode(18, INPUT);
      gpio_wakeup_enable(GPIO_NUM_4, GPIO_INTR_HIGH_LEVEL);
      gpio_wakeup_enable(GPIO_NUM_18, GPIO_INTR_LOW_LEVEL);
      esp_sleep_enable_gpio_wakeup();
      light();
      break;
    // Holds the wake pins before the sleep is set up, as ESPHome does.
    case 'k':
      for (int pin : {4, 18, 33}) {
        pinMode(pin, INPUT);
        gpio_hold_en(gpio_num_t(pin));
      }
      break;
    case 'v': Serial.printf("GPIO33 %d\n", digitalRead(33)); break;
    case 'E': esp_sleep_enable_ext0_wakeup(GPIO_NUM_33, 1); light(); break;
    case 'X': esp_sleep_enable_ext1_wakeup(BIT64(33), ESP_EXT1_WAKEUP_ANY_HIGH); light(); break;
    case 'R':
      uart_set_wakeup_threshold(UART_NUM_0, 3);
      esp_sleep_enable_uart_wakeup(UART_NUM_0);
      light();
      break;
    default: delay(1); return;
  }
  Serial.printf("%c done\n", letter);
}
