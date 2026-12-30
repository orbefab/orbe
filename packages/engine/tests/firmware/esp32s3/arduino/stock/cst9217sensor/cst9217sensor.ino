// A CST9217 touch controller through lewisxhe's SensorLib, set up as its example does. It prints
// each new point of the finger, draws for a while after it, and prints "up" once it is off.
#include <TouchDrv.hpp>
#include <Wire.h>

const int SDA_PIN = 9, SCL_PIN = 10, INT_PIN = 7, RST_PIN = 8;
// High: it reads the chip once INT falls. Low: it reads it all the time.
const int BY_INTERRUPT = 4;
// Low puts the chip to sleep. High wakes it, which resets it.
const int AWAKE = 5;
// A frame on the screen. A report then lands while the next read runs.
const int DRAW_US = 17000;

TouchDrvCST92xx touch;
volatile bool called;
bool asleep;
int lastX = -1, lastY = -1;

void IRAM_ATTR onInt() {
  called = true;
}

void setup() {
  Serial.begin(115200);
  pinMode(BY_INTERRUPT, INPUT);
  pinMode(AWAKE, INPUT);
  Wire.begin(SDA_PIN, SCL_PIN);
  touch.setPins(RST_PIN, INT_PIN);
  if (!touch.begin(Wire, 0x5A, SDA_PIN, SCL_PIN)) {
    Serial.println("no touch chip");
    while (true) delay(1000);
  }
  attachInterrupt(INT_PIN, onInt, FALLING);
  Serial.printf("ready %s\n", touch.getModelName());
}

void show(int x, int y) {
  if (x == lastX && y == lastY) return;
  lastX = x;
  lastY = y;
  if (x < 0) {
    Serial.println("up");
    return;
  }
  Serial.printf("at %d %d\n", x, y);
  delayMicroseconds(DRAW_US);
}

void loop() {
  bool sleep = digitalRead(AWAKE) == LOW;
  if (sleep && !asleep) {
    touch.sleep();
    Serial.println("asleep");
  } else if (!sleep && asleep) {
    // SensorLib's sleep() turns off the pins' drivers, and its reset() counts on them.
    pinMode(RST_PIN, OUTPUT);
    pinMode(INT_PIN, INPUT);
    touch.reset();
    delay(50);
    attachInterrupt(INT_PIN, onInt, FALLING);
    Serial.println("awake");
  }
  asleep = sleep;
  if (asleep || (digitalRead(BY_INTERRUPT) && !called)) {
    delay(1);
    return;
  }
  called = false;
  const TouchPoints &points = touch.getTouchPoints();
  if (points.hasPoints()) show(points.getPoint(0).x, points.getPoint(0).y);
  else show(-1, -1);
  // Asked again before the next report, the chip has none, and SensorLib gives no point then.
  if (!digitalRead(BY_INTERRUPT)) delay(12);
}
