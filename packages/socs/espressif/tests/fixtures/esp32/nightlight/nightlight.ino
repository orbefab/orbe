// A night light that sleeps between presses of its button, which puts 3.3 V on GPIO33. Each press
// switches a relay on GPIO26, an RTC pin, and a lamp on GPIO18, and both stay as they are asleep.
#include <driver/gpio.h>

RTC_DATA_ATTR bool lit;

void setup() {
  Serial.begin(115200);
  bool pressed = esp_sleep_get_wakeup_cause() == ESP_SLEEP_WAKEUP_EXT0;
  lit = pressed ? !lit : lit;
  Serial.printf("%s, light %s\n", pressed ? "button" : "power", lit ? "on" : "off");
  for (int pin : {18, 26}) {
    pinMode(pin, OUTPUT);
    digitalWrite(pin, lit);
    gpio_hold_dis((gpio_num_t)pin);
    gpio_hold_en((gpio_num_t)pin);
  }
  gpio_deep_sleep_hold_en();
  pinMode(33, INPUT);
  while (digitalRead(33)) {
    delay(10);
  }
  // A bounce of the button as it opens would wake the chip again.
  delay(20);
  Serial.flush();
  esp_sleep_enable_ext0_wakeup(GPIO_NUM_33, 1);
  esp_deep_sleep_start();
}

void loop() {}
