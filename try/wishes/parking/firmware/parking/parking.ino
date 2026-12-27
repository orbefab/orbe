// Beeps faster the closer something comes to the HC-SR04, and goes on without a break below 5 cm.
const uint8_t TRIG = 9, ECHO = 10, BUZZER = 8, LAMP = 13;

void setup() {
  Serial.begin(115200);
  pinMode(TRIG, OUTPUT);
  pinMode(ECHO, INPUT);
  pinMode(LAMP, OUTPUT);
}

float centimetres() {
  digitalWrite(TRIG, HIGH);
  delayMicroseconds(10);
  digitalWrite(TRIG, LOW);
  unsigned long us = pulseIn(ECHO, HIGH, 30000UL);
  return us == 0 ? 400 : us * 0.0343f / 2;
}

void loop() {
  static unsigned long next = 0, said = 0;
  static bool on = false;
  float cm = centimetres();
  if (millis() - said > 250) {
    said = millis();
    Serial.println(cm, 1);
  }
  // Above 1 m it is quiet. The break between two beeps is as long as 6 ms for each centimetre.
  unsigned long gap = cm >= 100 ? 0 : cm < 5 ? 1 : (unsigned long)(cm * 6);
  if (gap == 0) on = false;
  else if (gap == 1) on = true;
  else if (millis() >= next) {
    on = !on;
    next = millis() + (on ? 50 : gap);
  }
  if (on) tone(BUZZER, 440);
  else noTone(BUZZER);
  digitalWrite(LAMP, on);
  delay(20);
}
