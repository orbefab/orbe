// A QMI8658 motion sensor through Waveshare's component on ESP-IDF's I2C driver, set up as its
// example does. It asks the chip for a new sample all the time, and prints the acceleration in
// thousandths of g, the rotation in degrees per second and the temperature each time they change.
#include "qmi8658.h"

const gpio_num_t SDA_PIN = GPIO_NUM_9, SCL_PIN = GPIO_NUM_10;
// High: it reads the Z axis alone, the high byte in one transfer and the low byte in the next.
const int APART = 4;
// The ranges, as a number from 0 to 7. A new number sets them on the running chip.
const int RANGE[] = {1, 2, 3};

qmi8658_dev_t imu;
int range = -1;
char last[100];

int pickedRange() {
  int picked = 0;
  for (int k = 0; k < 3; k++) picked |= digitalRead(RANGE[k]) << k;
  return picked;
}

void setUp() {
  range = pickedRange();
  qmi8658_set_accel_range(&imu, (qmi8658_accel_range_t)(range & 3));
  qmi8658_set_gyro_range(&imu, (qmi8658_gyro_range_t)range);
  Serial.printf("ready %d\n", range);
}

void setup() {
  Serial.begin(115200);
  for (int pin : {APART, RANGE[0], RANGE[1], RANGE[2]}) pinMode(pin, INPUT);
  i2c_master_bus_config_t wires = {};
  wires.i2c_port = I2C_NUM_0;
  wires.sda_io_num = SDA_PIN;
  wires.scl_io_num = SCL_PIN;
  wires.clk_source = I2C_CLK_SRC_DEFAULT;
  wires.glitch_ignore_cnt = 7;
  i2c_master_bus_handle_t bus;
  ESP_ERROR_CHECK(i2c_new_master_bus(&wires, &bus));
  if (qmi8658_init(&imu, bus, QMI8658_ADDRESS_HIGH) != ESP_OK) {
    Serial.println("no motion chip");
    while (true) delay(1000);
  }
  setUp();
}

void show(const char *line) {
  if (strcmp(line, last) == 0) return;
  strcpy(last, line);
  Serial.println(line);
}

void loop() {
  if (pickedRange() != range) setUp();
  char line[100];
  if (digitalRead(APART)) {
    uint8_t high, low;
    if (qmi8658_read_register(&imu, QMI8658_AZ_H, &high, 1) != ESP_OK) return;
    if (qmi8658_read_register(&imu, QMI8658_AZ_L, &low, 1) != ESP_OK) return;
    snprintf(line, sizeof line, "z %d", (int16_t)(high << 8 | low));
    show(line);
    return;
  }
  bool ready;
  if (qmi8658_is_data_ready(&imu, &ready) != ESP_OK || !ready) {
    delay(1);
    return;
  }
  qmi8658_data_t data;
  if (qmi8658_read_sensor_data(&imu, &data) != ESP_OK) return;
  snprintf(line, sizeof line, "%.0f %.0f %.0f mg %.1f %.1f %.1f dps %.1f C", data.accelX,
           data.accelY, data.accelZ, data.gyroX, data.gyroY, data.gyroZ, data.temperature);
  show(line);
}
