#include <ESP32Servo.h>

const int servoPin = 18;
const int angles[] = {0, 90, 180};

Servo servo;

void setup() {
  Serial.begin(115200);
  servo.attach(servoPin);
  Serial.println("ready");
}

void loop() {
  for (int angle : angles) {
    servo.write(angle);
    Serial.printf("angle %d\n", angle);
    delay(500);
  }
}
