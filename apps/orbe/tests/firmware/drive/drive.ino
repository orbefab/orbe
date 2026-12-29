// Drives a motor through one bridge of an L298: IN1 on D8, IN2 on D7 and ENA on D9, whose PWM
// is 490 Hz. Forward, half duty, a short brake, forward again, a coast, then reverse.
const int IN1 = 8, IN2 = 7, ENA = 9;

void drive(int in1, int in2, int duty, int ms) {
  digitalWrite(IN1, in1);
  digitalWrite(IN2, in2);
  analogWrite(ENA, duty);
  delay(ms);
}

void setup() {
  pinMode(IN1, OUTPUT);
  pinMode(IN2, OUTPUT);
  drive(HIGH, LOW, 255, 300);
  drive(HIGH, LOW, 128, 300);
  drive(HIGH, LOW, 255, 200);
  drive(LOW, LOW, 255, 200);
  drive(HIGH, LOW, 255, 300);
  drive(HIGH, LOW, 0, 200);
  drive(LOW, HIGH, 255, 300);
  drive(LOW, HIGH, 0, 0);
}

void loop() {}
