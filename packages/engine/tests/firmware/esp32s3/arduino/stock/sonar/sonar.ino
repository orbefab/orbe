// The usual HC-SR04 sketch, twenty times over, then one trigger too short for the sensor.
const int trigPin = 4;
const int echoPin = 5;

float distance(int width) {
  digitalWrite(trigPin, LOW);
  delayMicroseconds(2);
  digitalWrite(trigPin, HIGH);
  delayMicroseconds(width);
  digitalWrite(trigPin, LOW);
  long duration = pulseIn(echoPin, HIGH, 30000);
  return duration * 0.0343 / 2;
}

void setup() {
  Serial.begin(115200);
  pinMode(trigPin, OUTPUT);
  pinMode(echoPin, INPUT);
  int right = 0;
  for (int i = 0; i < 20; i++) {
    float cm = distance(10);
    right += cm > 99 && cm < 101;
    delayMicroseconds(200);
  }
  Serial.printf("10 us: %d of 20\n", right);
  delay(100);
  Serial.printf("2 us: %.1f cm\n", distance(2));
}

void loop() {}
