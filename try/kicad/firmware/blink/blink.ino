// Blinks the board's LED on IO13 and says so. BOOT holds it on.
void setup() {
  Serial.begin(115200);
  pinMode(13, OUTPUT);
  pinMode(0, INPUT_PULLUP);
  Serial.println("hello");
}

void loop() {
  digitalWrite(13, HIGH);
  delay(100);
  digitalWrite(13, digitalRead(0) == LOW);
  delay(100);
}
