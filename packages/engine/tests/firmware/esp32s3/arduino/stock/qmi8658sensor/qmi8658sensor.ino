// A QMI8658 motion sensor through lewisxhe's SensorLib, set up as its data-ready example does. It
// prints the acceleration in g and the rotation in degrees per second each time they change.
#include <ImuDrv.hpp>
#include <Wire.h>

const int SDA_PIN = 9, SCL_PIN = 10, INT_PIN = 7;
// High: it reads the chip once INT2 rises. Low: it asks the chip all the time.
const int BY_INTERRUPT = 4;
// High: 28 samples a second. Low: it asks for 896.8, and SensorLib picks the next rate up, 1793.6.
const int SLOW = 5;
// The ranges, as a number from 0 to 4. A new number resets the chip and sets it up again.
const int RANGE[] = {1, 2, 3};

using Accel = AccelFullScaleRange;
using Gyro = GyroFullScaleRange;
const Accel ACCELS[] = {Accel::FS_2G, Accel::FS_4G, Accel::FS_8G, Accel::FS_16G, Accel::FS_16G};
const Gyro GYROS[] = {Gyro::FS_125_DPS, Gyro::FS_250_DPS, Gyro::FS_500_DPS, Gyro::FS_1000_DPS,
                      Gyro::FS_2000_DPS};

SensorQMI8658 imu;
volatile bool called;
int range = -1;
char last[80];

void IRAM_ATTR onInt() {
  called = true;
}

int pickedRange() {
  int picked = 0;
  for (int k = 0; k < 3; k++) picked |= digitalRead(RANGE[k]) << k;
  return min(picked, 4);
}

void setUp() {
  range = pickedRange();
  float rate = digitalRead(SLOW) ? 28 : 896.8;
  imu.configAccel(ACCELS[range], rate);
  imu.configGyro(GYROS[range], rate);
  imu.enableDataReadyInterrupt();
  imu.enableAccel();
  imu.enableGyro();
  Serial.printf("ready %d\n", range);
}

void setup() {
  Serial.begin(115200);
  for (int pin : {BY_INTERRUPT, SLOW, RANGE[0], RANGE[1], RANGE[2]}) pinMode(pin, INPUT);
  pinMode(INT_PIN, INPUT);
  if (!imu.begin(Wire, 0x6B, SDA_PIN, SCL_PIN)) {
    Serial.println("no motion chip");
    while (true) delay(1000);
  }
  setUp();
  attachInterrupt(INT_PIN, onInt, RISING);
}

void loop() {
  if (pickedRange() != range) {
    if (!imu.reset()) Serial.println("no reset");
    setUp();
  }
  if (digitalRead(BY_INTERRUPT)) {
    if (!called) {
      delay(1);
      return;
    }
    called = false;
  } else if (!imu.isDataReady()) {
    delay(1);
    return;
  }
  AccelerometerData accel;
  GyroscopeData gyro;
  if (!imu.readAccel(accel) || !imu.readGyro(gyro)) return;
  char line[80];
  const float g = 9.80665;
  snprintf(line, sizeof line, "%.2f %.2f %.2f g %.1f %.1f %.1f dps", accel.mps2.x / g,
           accel.mps2.y / g, accel.mps2.z / g, gyro.dps.x, gyro.dps.y, gyro.dps.z);
  if (strcmp(line, last) == 0) return;
  strcpy(last, line);
  Serial.println(line);
}
