#include <Servo.h>

// Each press opens the lid or closes it.
const int BUTTON = 2;
const int SHUT = 90;
const int OPEN = 175;

Servo servo;
int angle = SHUT;
int target = SHUT;

void setup() {
  Serial.begin(9600);
  pinMode(BUTTON, INPUT_PULLUP);
  servo.attach(9);
  servo.write(angle);
  Serial.println("ready");
}

void loop() {
  static bool was = false;
  bool pressed = digitalRead(BUTTON) == LOW;
  if (pressed && !was) {
    target = target == SHUT ? OPEN : SHUT;
    Serial.println(target == OPEN ? "open" : "shut");
  }
  was = pressed;
  if (angle != target) {
    angle += target > angle ? 1 : -1;
    servo.write(angle);
  }
  delay(12);
}
