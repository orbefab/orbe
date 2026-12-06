#include <avr/sleep.h>

// Sleeps in power-down until a button pulls D2 low, then prints how long millis() says it
// slept. Timer0 stops in power-down, so millis() does not count the sleep. It sleeps again
// once the button is let go.
void wake() {}

void setup() {
  pinMode(2, INPUT_PULLUP);
  Serial.begin(115200);
}

void loop() {
  Serial.println("sleep");
  Serial.flush();
  unsigned long before = millis();
  set_sleep_mode(SLEEP_MODE_PWR_DOWN);
  noInterrupts();
  sleep_enable();
  attachInterrupt(digitalPinToInterrupt(2), wake, LOW);
  interrupts();
  sleep_cpu();
  sleep_disable();
  detachInterrupt(digitalPinToInterrupt(2));
  Serial.print("woke after ");
  Serial.print(millis() - before);
  Serial.println(" ms");
  while (digitalRead(2) == LOW) {
  }
  delay(50);
}
