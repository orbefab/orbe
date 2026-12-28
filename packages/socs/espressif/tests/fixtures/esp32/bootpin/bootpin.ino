// Prints the level of a DevKitC's Boot button, read with no pull of the chip's own.
void setup() {
  Serial.begin(115200);
  pinMode(0, INPUT);
}

void loop() {
  Serial.printf("boot=%d\n", digitalRead(0));
  delay(100);
}
