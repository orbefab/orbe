// HC-SR04 ultrasonic distance sensor on an Arduino Nano.
// TRIG on D9, ECHO on D10. Pulses TRIG for 10 us, measures ECHO with pulseIn, and prints
// the distance in centimetres over Serial at 115200 baud every 250 ms.

const uint8_t TRIG_PIN = 9;
const uint8_t ECHO_PIN = 10;

void setup() {
  Serial.begin(115200);
  pinMode(TRIG_PIN, OUTPUT);
  digitalWrite(TRIG_PIN, LOW);
  pinMode(ECHO_PIN, INPUT);
}

void loop() {
  digitalWrite(TRIG_PIN, LOW);
  delayMicroseconds(2);
  digitalWrite(TRIG_PIN, HIGH);
  delayMicroseconds(10);
  digitalWrite(TRIG_PIN, LOW);

  unsigned long duration = pulseIn(ECHO_PIN, HIGH, 45000UL);
  if (duration == 0 || duration >= 35000UL) {
    Serial.println("Out of range");
  } else {
    // Round-trip speed of sound in dry air at 20 C is 343 m/s (0.0343 cm/us).
    float cm = (duration * 0.0343f) / 2.0f;
    Serial.print("Distance: ");
    Serial.print(cm, 1);
    Serial.println(" cm");
  }
  delay(250);
}
