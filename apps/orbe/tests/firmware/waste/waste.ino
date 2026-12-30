volatile float level = 0;

void waste() {
  digitalWrite(7, HIGH);
  for (int i = 0; i < 400; i++) level = sqrt(level + i);
  digitalWrite(7, LOW);
}

void blink() {
  digitalWrite(13, !digitalRead(13));
}

void setup() {
  pinMode(7, OUTPUT);
  pinMode(13, OUTPUT);
}

void loop() {
  waste();
  blink();
  delay(5);
}
