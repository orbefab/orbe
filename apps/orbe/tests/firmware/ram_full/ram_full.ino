// Fills an array of 950 ints on the stack, 1900 of the Nano's 2048 bytes of RAM. The stack then
// covers the sketch's own variables, Serial's buffers among them, and stays over 0x0100.
void setup() {
  Serial.begin(115200);
  Serial.println("start");
}

void loop() {
  volatile int samples[950];
  for (int i = 0; i < 950; i++) samples[i] = i;
  long sum = 0;
  for (int i = 0; i < 950; i++) sum += samples[i];
  Serial.println(sum);
  delay(10);
}
