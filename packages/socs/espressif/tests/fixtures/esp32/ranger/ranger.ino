// Measures with an HC-SR04 ten times a second, and switches a relay on while something is within
// 20 cm.
const uint8_t TRIG = 18;
const uint8_t ECHO = 19;
const uint8_t RELAY = 23;

void setup() {
  Serial.begin(115200);
  pinMode(TRIG, OUTPUT);
  pinMode(ECHO, INPUT);
  pinMode(RELAY, OUTPUT);
}

void loop() {
  digitalWrite(TRIG, HIGH);
  delayMicroseconds(10);
  digitalWrite(TRIG, LOW);
  unsigned long us = pulseIn(ECHO, HIGH, 30000);
  Serial.printf("%.1f cm\n", us / 58.0);
  digitalWrite(RELAY, us > 0 && us < 20 * 58);
  delay(100);
}
