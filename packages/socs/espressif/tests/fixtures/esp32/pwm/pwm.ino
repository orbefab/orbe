// Dims pins every way the Arduino core has: analogWrite, two channels on one timer, one channel
// on two pins, a low-speed channel, a changed frequency, 1 Hz, 40 MHz and a tone.
void report(const char *what) {
  Serial.printf("%s at %lu\n", what, millis());
}

void setup() {
  Serial.begin(115200);
  // Channel 0 at the core's defaults, 1 kHz and 8 bits, then a step of 1, all off and all on.
  analogWrite(2, 64);
  // Channels 1 and 2 share a timer.
  ledcAttach(4, 5000, 10);
  ledcAttach(5, 5000, 10);
  ledcWrite(4, 256);
  ledcWrite(5, 1);
  // Channel 8, the first low-speed one, reaches two pins, one of them inverted.
  ledcAttachChannel(18, 20000, 8, 8);
  ledcAttachChannel(19, 20000, 8, 8);
  ledcOutputInvert(19, true);
  ledcWrite(18, 51);
  // A period of 1 s, set half on while it waits for its first overflow.
  ledcAttach(21, 1, 10);
  Serial.printf("%lu %lu %lu\n", ledcReadFreq(4), ledcReadFreq(18), ledcRead(4));
  report("started");

  delay(20);
  analogWrite(2, 65);
  ledcChangeFrequency(4, 10000, 10);
  tone(22, 440, 20);
  report("changed");
  delay(20);
  analogWrite(2, 0);
  ledcWrite(18, 0);
  report("off");
  delay(20);
  analogWrite(2, 255);
  ledcWrite(18, 255);
  report("on");
  delay(20);
  ledcDetach(5);
  report("detached");

  bool fast = ledcAttachChannel(23, 40000000, 1, 9);
  ledcWrite(23, 1);
  delay(1);
  Serial.printf("%d %lu %lu\n", fast, ledcRead(23), ledcReadFreq(23));
  ledcDetach(23);
  report("fast");
  delay(1920);
  ledcWrite(21, 512);
  delay(1100);
  report("slow");
}

void loop() {
  delay(1000);
}
