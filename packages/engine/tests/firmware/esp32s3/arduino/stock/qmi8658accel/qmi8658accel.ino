// A QMI8658 motion sensor through SensorLib 0.3.3, the copy in the examples of the Waveshare
// ESP32-S3-Touch-AMOLED-1.75C, in the order of calls of their motion example: the accelerometer
// alone, at 4 g and 1000 Hz. This version asks for the result of a reset right after it. The sketch
// prints how long the start took, then the acceleration in g each time it changes.
#include <SensorQMI8658.hpp>
#include <Wire.h>

const int SDA_PIN = 9, SCL_PIN = 10;

SensorQMI8658 imu;
char last[40];

void setup() {
  Serial.begin(115200);
  Wire.begin(SDA_PIN, SCL_PIN);
  unsigned long from = millis();
  if (!imu.begin(Wire, QMI8658_L_SLAVE_ADDRESS, SDA_PIN, SCL_PIN)) {
    Serial.println("no motion chip");
    while (true) delay(1000);
  }
  unsigned long took = millis() - from;
  imu.configAccelerometer(SensorQMI8658::ACC_RANGE_4G, SensorQMI8658::ACC_ODR_1000Hz,
                          SensorQMI8658::LPF_MODE_0);
  imu.enableAccelerometer();
  Serial.printf("ready after %lu ms\n", took);
}

void loop() {
  delay(5);
  float x, y, z;
  if (!imu.getDataReady() || !imu.getAccelerometer(x, y, z)) return;
  char line[40];
  snprintf(line, sizeof line, "%.2f %.2f %.2f g", x, y, z);
  if (strcmp(line, last) == 0) return;
  strcpy(last, line);
  Serial.println(line);
}
