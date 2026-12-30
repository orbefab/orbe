// Drives a 1:48 TT gear motor through an L298N module from a 4xAA 6 V pack:
// forward, half-duty PWM, brake, coast and reverse using plain digitalWrite and analogWrite.
const int ENA = 9;
const int IN1 = 8;
const int IN2 = 7;

void setup() {
  pinMode(ENA, OUTPUT);
  pinMode(IN1, OUTPUT);
  pinMode(IN2, OUTPUT);
}

void loop() {
  // Forward at full duty
  digitalWrite(IN1, HIGH);
  digitalWrite(IN2, LOW);
  analogWrite(ENA, 255);
  delay(250);

  // Forward at half duty (490 Hz PWM on D9)
  analogWrite(ENA, 128);
  delay(250);

  // Full speed again, then active brake (both inputs low with ENA high)
  analogWrite(ENA, 255);
  delay(150);
  digitalWrite(IN1, LOW);
  digitalWrite(IN2, LOW);
  delay(100);

  // Full speed again, then coast (ENA low opens the bridge)
  digitalWrite(IN1, HIGH);
  digitalWrite(IN2, LOW);
  delay(150);
  analogWrite(ENA, 0);
  delay(100);

  // Reverse at full duty
  digitalWrite(IN1, LOW);
  digitalWrite(IN2, HIGH);
  analogWrite(ENA, 255);
  delay(250);

  // Stop before repeating
  analogWrite(ENA, 0);
  delay(500);
}
