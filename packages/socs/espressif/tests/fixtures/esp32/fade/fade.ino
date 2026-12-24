// Fades three pins at once: one on a high-speed channel, one on a low-speed channel, and one
// that fades up and then down again from its interrupts.
volatile int ends;

void ARDUINO_ISR_ATTR ended() {
  ends++;
}

void setup() {
  Serial.begin(115200);
  ledcAttach(2, 5000, 10);
  ledcAttachChannel(4, 4000, 12, 8);
  ledcAttach(5, 1000, 8);
  ledcFadeWithInterrupt(2, 0, 1023, 40, ended);
  ledcFadeWithInterrupt(4, 4095, 100, 30, ended);
  ledcFadeWithInterrupt(5, 0, 200, 50, ended);
  unsigned long start = millis();
  Serial.println("fading");
  while (ends < 3) delay(1);
  Serial.printf("%d ends after %lu ms: %lu %lu %lu\n", ends, millis() - start, ledcRead(2),
                ledcRead(4), ledcRead(5));
  ledcFade(5, 200, 0, 30);
  delay(40);
  Serial.printf("down to %lu\n", ledcRead(5));
}

void loop() {
  delay(1000);
}
