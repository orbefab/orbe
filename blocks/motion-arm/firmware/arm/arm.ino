#include <Servo.h>

// Each press lifts the arm from level to 60 degrees above it, or lowers it back.
const int BUTTON = 2;
const int LEVEL = 90;
const int UP = 150;

Servo servo;
int angle = LEVEL;
int target = LEVEL;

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
    target = target == LEVEL ? UP : LEVEL;
    Serial.println(target == UP ? "lift" : "lower");
  }
  was = pressed;
  if (angle != target) {
    angle += target > angle ? 1 : -1;
    servo.write(angle);
  }
  delay(12);
}
