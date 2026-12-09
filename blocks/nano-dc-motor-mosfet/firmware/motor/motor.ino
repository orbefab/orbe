// Runs a small DC motor through a MOSFET on D9: full speed, a coast, half duty and an eighth,
// then a stop. analogWrite on D9 is PWM at about 490 Hz.
const int motor = 9;

void run(int duty, unsigned long ms) {
  analogWrite(motor, duty);
  Serial.print("duty=");
  Serial.println(duty);
  delay(ms);
}

void setup() {
  pinMode(motor, OUTPUT);
  Serial.begin(9600);
}

void loop() {
  run(255, 500);  // full on: the motor starts from rest
  run(0, 400);    // off: the motor coasts and its back-EMF falls with its speed
  run(128, 600);  // half duty
  run(32, 600);   // an eighth
  run(0, 1500);   // off: the motor coasts to a stop
}
