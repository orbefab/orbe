// A CST9217 touch controller through Espressif's esp_lcd_touch and Waveshare's driver for it, set
// up as its README does. It prints each new point of the finger, and "up" once it is off.
#include "driver/i2c_master.h"
#include "esp_lcd_panel_io.h"
#include "esp_lcd_touch_cst9217.h"

const gpio_num_t SDA_PIN = GPIO_NUM_9, SCL_PIN = GPIO_NUM_10;
const gpio_num_t INT_PIN = GPIO_NUM_7, RST_PIN = GPIO_NUM_8;
// High: it reads the chip once INT falls. Low: it reads it all the time.
const int BY_INTERRUPT = 4;
// Low holds the chip in reset.
const int AWAKE = 5;

esp_lcd_touch_handle_t touch;
volatile bool called;
bool held;
int lastX = -1, lastY = -1;

void IRAM_ATTR onInt(esp_lcd_touch_handle_t) {
  called = true;
}

void setup() {
  Serial.begin(115200);
  pinMode(BY_INTERRUPT, INPUT);
  pinMode(AWAKE, INPUT);

  i2c_master_bus_config_t wires = {};
  wires.i2c_port = I2C_NUM_0;
  wires.sda_io_num = SDA_PIN;
  wires.scl_io_num = SCL_PIN;
  wires.clk_source = I2C_CLK_SRC_DEFAULT;
  wires.glitch_ignore_cnt = 7;
  i2c_master_bus_handle_t bus;
  ESP_ERROR_CHECK(i2c_new_master_bus(&wires, &bus));

  esp_lcd_panel_io_i2c_config_t to = ESP_LCD_TOUCH_IO_I2C_CST9217_CONFIG();
  to.scl_speed_hz = 400000;
  esp_lcd_panel_io_handle_t io;
  ESP_ERROR_CHECK(esp_lcd_new_panel_io_i2c(bus, &to, &io));

  esp_lcd_touch_config_t config = {};
  config.x_max = 466;
  config.y_max = 466;
  config.rst_gpio_num = RST_PIN;
  config.int_gpio_num = INT_PIN;
  config.interrupt_callback = onInt;
  if (esp_lcd_touch_new_i2c_cst9217(io, &config, &touch) != ESP_OK) {
    Serial.println("no touch chip");
    while (true) delay(1000);
  }
  Serial.println("ready");
}

void show(int x, int y) {
  if (x == lastX && y == lastY) return;
  lastX = x;
  lastY = y;
  if (x < 0) Serial.println("up");
  else Serial.printf("at %d %d\n", x, y);
}

void loop() {
  bool hold = digitalRead(AWAKE) == LOW;
  if (hold != held) {
    gpio_set_level(RST_PIN, !hold);
    if (!hold) delay(50);
    Serial.println(hold ? "held" : "let go");
  }
  held = hold;
  if (held || (digitalRead(BY_INTERRUPT) && !called)) {
    delay(1);
    return;
  }
  called = false;
  if (esp_lcd_touch_read_data(touch) != ESP_OK) return;
  uint16_t x, y;
  uint8_t fingers;
  if (esp_lcd_touch_get_coordinates(touch, &x, &y, NULL, &fingers, 1)) show(x, y);
  else show(-1, -1);
  delay(2);
}
