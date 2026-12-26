// Each press starts the motor or stops it.
const int BUTTON = 2;
const int MOTOR = 9;

bool on = false;

void setup() {
  Serial.begin(9600);
  pinMode(BUTTON, INPUT_PULLUP);
  pinMode(MOTOR, OUTPUT);
  Serial.println("ready");
}

void loop() {
  static bool was = false;
  bool pressed = digitalRead(BUTTON) == LOW;
  if (pressed && !was) {
    on = !on;
    digitalWrite(MOTOR, on);
    Serial.println(on ? "go" : "stop");
  }
  was = pressed;
  delay(10);
}
