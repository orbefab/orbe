// A 466 by 466 CO5300 screen through Espressif's esp_lcd_co5300, as its README sets it up. Each
// step prints its name once it shows, and then holds still.
#include "driver/gpio.h"
#include "driver/spi_master.h"
#include "esp_heap_caps.h"
#include "esp_lcd_co5300.h"
#include "esp_lcd_panel_io.h"
#include "esp_lcd_panel_ops.h"

const int CS = 12, SCLK = 38, D0 = 4, D1 = 5, D2 = 6, D3 = 7, RST = 1, TE = 13;
const int SIDE = 466, STRIP = 20;
// 16 bits a pixel, high byte first.
const uint16_t RED = 0x00f8, GREEN = 0xe007, BLUE = 0x1f00, WHITE = 0xffff;

esp_lcd_panel_io_handle_t io;
esp_lcd_panel_handle_t panel;
SemaphoreHandle_t sent;
uint16_t *strip;
volatile int pulses;

bool IRAM_ATTR onSent(esp_lcd_panel_io_handle_t, esp_lcd_panel_io_event_data_t *, void *) {
  BaseType_t woke = pdFALSE;
  xSemaphoreGiveFromISR(sent, &woke);
  return woke;
}

void IRAM_ATTR onPulse() {
  pulses = pulses + 1;
}

void say(const char *what) {
  Serial.println(what);
  delay(20);
}

// Red, green, blue and white quarters, from the top left.
void quarters() {
  for (int y = 0; y < SIDE; y += STRIP) {
    int rows = min(STRIP, SIDE - y);
    for (int row = 0; row < rows; row++) {
      bool top = y + row < SIDE / 2;
      for (int x = 0; x < SIDE; x++) {
        bool left = x < SIDE / 2;
        strip[row * SIDE + x] = top ? (left ? RED : GREEN) : (left ? BLUE : WHITE);
      }
    }
    esp_lcd_panel_draw_bitmap(panel, 0, y, SIDE, y + rows, strip);
    xSemaphoreTake(sent, portMAX_DELAY);
  }
}

void command(uint8_t code) {
  esp_lcd_panel_io_tx_param(io, 0x02 << 24 | code << 8, NULL, 0);
}

int pulsesIn100ms() {
  pulses = 0;
  delay(100);
  return pulses;
}

void setup() {
  Serial.begin(115200);
  sent = xSemaphoreCreateBinary();
  strip = (uint16_t *)heap_caps_malloc(SIDE * STRIP * 2, MALLOC_CAP_DMA);
  pinMode(TE, INPUT);
  attachInterrupt(TE, onPulse, RISING);

  spi_bus_config_t bus = {};
  bus.sclk_io_num = SCLK;
  bus.data0_io_num = D0;
  bus.data1_io_num = D1;
  bus.data2_io_num = D2;
  bus.data3_io_num = D3;
  bus.max_transfer_sz = SIDE * STRIP * 2;
  ESP_ERROR_CHECK(spi_bus_initialize(SPI2_HOST, &bus, SPI_DMA_CH_AUTO));
  esp_lcd_panel_io_spi_config_t config = CO5300_PANEL_IO_QSPI_CONFIG(CS, onSent, NULL);
  ESP_ERROR_CHECK(esp_lcd_new_panel_io_spi((esp_lcd_spi_bus_handle_t)SPI2_HOST, &config, &io));
  co5300_vendor_config_t vendor = {};
  vendor.flags.use_qspi_interface = 1;
  esp_lcd_panel_dev_config_t device = {};
  device.reset_gpio_num = RST;
  device.rgb_ele_order = LCD_RGB_ELEMENT_ORDER_RGB;
  device.bits_per_pixel = 16;
  device.vendor_config = &vendor;
  ESP_ERROR_CHECK(esp_lcd_new_panel_co5300(io, &device, &panel));
  ESP_ERROR_CHECK(esp_lcd_panel_reset(panel));
  ESP_ERROR_CHECK(esp_lcd_panel_init(panel));
  ESP_ERROR_CHECK(esp_lcd_panel_set_gap(panel, 6, 0));
  ESP_ERROR_CHECK(esp_lcd_panel_disp_on_off(panel, true));

  quarters();
  say("picture");
  Serial.printf("te on %d\n", pulsesIn100ms());
  command(0x34);
  Serial.printf("te off %d\n", pulsesIn100ms());
  esp_lcd_panel_co5300_set_brightness(panel, 50);
  say("half light");
  esp_lcd_panel_disp_sleep(panel, true);
  say("asleep");
  esp_lcd_panel_disp_sleep(panel, false);
  esp_lcd_panel_disp_on_off(panel, true);
  quarters();
  say("awake");

  // Reset the screen while a strip is still on its way, then start it again.
  esp_lcd_panel_draw_bitmap(panel, 0, 0, SIDE, STRIP, strip);
  delayMicroseconds(300);
  gpio_set_level((gpio_num_t)RST, LOW);
  say("cut off");
  xSemaphoreTake(sent, portMAX_DELAY);
  gpio_set_level((gpio_num_t)RST, HIGH);
  delay(120);
  esp_lcd_panel_init(panel);
  esp_lcd_panel_disp_on_off(panel, true);
  quarters();
  say("started again");

  // Three columns and rows from an odd place, which the chip does not promise to take.
  for (int k = 0; k < 9; k++) {
    strip[k] = WHITE;
  }
  esp_lcd_panel_draw_bitmap(panel, 101, 51, 104, 54, strip);
  xSemaphoreTake(sent, portMAX_DELAY);
  say("odd place");
}

void loop() {
  delay(1000);
}
