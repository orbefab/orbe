// Two servos and a changed angle, with the ESP32Servo library.
#include <ESP32Servo.h>

Servo pan, tilt;

void setup() {
  Serial.begin(115200);
  pan.setPeriodHertz(50);
  tilt.setPeriodHertz(50);
  pan.attach(18, 500, 2400);
  tilt.attach(19, 1000, 2000);
  pan.write(90);
  tilt.write(0);
  delay(100);
  pan.write(180);
  tilt.writeMicroseconds(1700);
  delay(100);
  Serial.printf("%d %d\n", pan.read(), tilt.readMicroseconds());
  pan.detach();
  delay(60);
  Serial.println("done");
}

void loop() {
  delay(1000);
}
