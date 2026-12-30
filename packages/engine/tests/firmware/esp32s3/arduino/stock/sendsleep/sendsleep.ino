// Sends a byte to a 74HC595 and a colour to eight pixels, then both again at once and for longer.
// It sleeps deeply before the SPI transfer is over, or the second time restarts after it, and does
// all of it again at each start.
#include <SPI.h>
#include <driver/spi_master.h>
#include <esp_sleep.h>

const int LATCH = 10, PIXELS = 4, LONG = 40;
RTC_DATA_ATTR int boots;
rmt_data_t bits[LONG * 24];

int pixels(int count, uint32_t grb) {
  for (int i = 0; i < count * 24; i++) {
    bool one = grb >> (23 - i % 24) & 1;
    bits[i].level0 = 1;
    bits[i].duration0 = one ? 8 : 4;
    bits[i].level1 = 0;
    bits[i].duration1 = one ? 4 : 8;
  }
  return count * 24;
}

void setup() {
  Serial.begin(115200);
  boots++;
  pinMode(LATCH, OUTPUT);
  digitalWrite(LATCH, LOW);
  SPI.begin(12, -1, 11, -1);
  SPI.beginTransaction(SPISettings(1000000, MSBFIRST, SPI_MODE0));
  SPI.transfer(0xA0 | boots);
  SPI.endTransaction();
  digitalWrite(LATCH, HIGH);
  SPI.end();
  rmtInit(PIXELS, RMT_TX_MODE, RMT_MEM_NUM_BLOCKS_1, 10000000);
  rmtWrite(PIXELS, bits, pixels(8, 0x100000 * boots), RMT_WAIT_FOR_EVER);
  Serial.printf("sent %d\n", boots);
  delay(20);

  spi_bus_config_t bus = {};
  bus.mosi_io_num = 11;
  bus.sclk_io_num = 12;
  bus.miso_io_num = bus.quadwp_io_num = bus.quadhd_io_num = -1;
  spi_device_interface_config_t to = {};
  to.clock_speed_hz = 100000;
  to.spics_io_num = -1;
  to.queue_size = 1;
  spi_device_handle_t device;
  spi_bus_initialize(SPI2_HOST, &bus, SPI_DMA_CH_AUTO);
  spi_bus_add_device(SPI2_HOST, &to, &device);
  static DMA_ATTR uint8_t out[400];
  memset(out, 0x55, sizeof out);
  static spi_transaction_t send = {};
  send.length = 8 * sizeof out;
  send.tx_buffer = out;
  pixels(LONG, 0x000030);
  spi_device_queue_trans(device, &send, portMAX_DELAY);
  rmtWriteAsync(PIXELS, bits, LONG * 24);
  delay(10);
  if (boots == 2) {
    delay(30);
    ESP.restart();
  }
  esp_sleep_enable_timer_wakeup(100000);
  esp_deep_sleep_start();
}

void loop() {}
