// Drives GPIO4 and GPIO16 high and GPIO18 low, each at the drive strength a sketch starts with and
// then for 20 ms at each of the four, the weakest first.
#include "driver/gpio.h"

const gpio_num_t pins[] = {GPIO_NUM_4, GPIO_NUM_16, GPIO_NUM_18};

void setup() {
  Serial.begin(115200);
  for (gpio_num_t pin : pins) {
    pinMode(pin, OUTPUT);
    digitalWrite(pin, pin != GPIO_NUM_18);
  }
  delay(20);
  for (int strength = 0; strength < 4; strength++) {
    for (gpio_num_t pin : pins) {
      gpio_set_drive_capability(pin, (gpio_drive_cap_t)strength);
    }
    Serial.printf("strength %d\n", strength);
    delay(20);
  }
}

void loop() { delay(1000); }
