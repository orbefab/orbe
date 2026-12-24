// Reads its own PWM pins, one with pulseIn and one with an interrupt at each edge.
#include <driver/gpio.h>

volatile unsigned rises, falls;

void ARDUINO_ISR_ATTR edge() {
  if (digitalRead(5)) rises++;
  else falls++;
}

void setup() {
  Serial.begin(115200);
  ledcAttach(4, 1000, 10);
  ledcWrite(4, 256);
  gpio_input_enable(GPIO_NUM_4);
  ledcAttach(5, 2000, 10);
  ledcWrite(5, 100);
  gpio_input_enable(GPIO_NUM_5);
  delay(5);
  unsigned long high = pulseIn(4, HIGH), low = pulseIn(4, LOW);
  Serial.printf("high %lu us, low %lu us\n", high, low);
  attachInterrupt(5, edge, CHANGE);
  delay(50);
  detachInterrupt(5);
  Serial.printf("%u rises, %u falls\n", rises, falls);
  ledcWrite(4, 0);
  delay(3);
  int level = digitalRead(4);
  ledcWrite(4, 1023);
  delay(3);
  Serial.printf("off reads %d, on reads %d\n", level, digitalRead(4));
}

void loop() {
  delay(1000);
}
