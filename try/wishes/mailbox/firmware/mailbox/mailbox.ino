// Lights the lamp while a letter stands in the box, nearer than its back wall.
const uint8_t TRIG = 9, ECHO = 10, LAMP = 6;

void setup() {
  Serial.begin(115200);
  pinMode(TRIG, OUTPUT);
  pinMode(ECHO, INPUT);
  pinMode(LAMP, OUTPUT);
}

void loop() {
  static bool here = false;
  digitalWrite(TRIG, HIGH);
  delayMicroseconds(10);
  digitalWrite(TRIG, LOW);
  unsigned long us = pulseIn(ECHO, HIGH, 30000UL);
  float cm = us == 0 ? 400 : us * 0.0343f / 2;
  bool now = cm < 8;
  if (now != here) Serial.println(now ? "A letter came" : "The box is empty");
  here = now;
  digitalWrite(LAMP, here);
  delay(60);
}
