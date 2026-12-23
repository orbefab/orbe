// Pins that move and pins that are read while a long SPI transfer goes out by itself: a CS and a
// DC the sketch drives, an LED, and the bus's own SCK and MOSI.
#include <driver/spi_master.h>

const int SCK_PIN = 14, MOSI_PIN = 13, CS = 4, DC = 2, LED = 5;
const int SIZE = 256;
uint8_t *out;
spi_device_handle_t device;
spi_transaction_t block;

void begin(int count) {
  block = {};
  block.length = 8 * count;
  block.tx_buffer = out;
  spi_device_queue_trans(device, &block, portMAX_DELAY);
}

void finish() {
  spi_transaction_t *done;
  spi_device_get_trans_result(device, &done, portMAX_DELAY);
}

void setup() {
  Serial.begin(115200);
  for (int pin : {CS, DC, LED}) pinMode(pin, OUTPUT);
  digitalWrite(CS, HIGH);
  spi_bus_config_t bus = {};
  bus.sclk_io_num = SCK_PIN;
  bus.mosi_io_num = MOSI_PIN;
  bus.miso_io_num = bus.quadwp_io_num = bus.quadhd_io_num = -1;
  spi_bus_initialize(SPI2_HOST, &bus, SPI_DMA_CH_AUTO);
  spi_device_interface_config_t config = {};
  config.clock_speed_hz = 1000000;
  config.spics_io_num = -1;
  config.queue_size = 1;
  spi_bus_add_device(SPI2_HOST, &config, &device);
  out = (uint8_t *)heap_caps_malloc(SIZE, MALLOC_CAP_DMA);
  for (int i = 0; i < SIZE; i++) out[i] = i * 7 + 1;

  // An LED in the middle of it changes nothing for the device.
  digitalWrite(CS, LOW);
  begin(SIZE);
  delayMicroseconds(500);
  digitalWrite(LED, HIGH);
  finish();
  digitalWrite(CS, HIGH);

  // DC in the middle, then CS up and down again, and at last CS up.
  digitalWrite(CS, LOW);
  begin(SIZE);
  delayMicroseconds(300);
  digitalWrite(DC, HIGH);
  delayMicroseconds(300);
  digitalWrite(CS, HIGH);
  delayMicroseconds(203);
  digitalWrite(CS, LOW);
  delayMicroseconds(400);
  digitalWrite(CS, HIGH);
  finish();

  // A buffer that changes behind the DMA and ahead of it.
  digitalWrite(CS, LOW);
  begin(SIZE);
  delayMicroseconds(700);
  out[0] = out[SIZE - 1] = 0xee;
  finish();
  digitalWrite(CS, HIGH);

  int sck = 0, mosi = 0, reads = 0;
  digitalWrite(CS, LOW);
  begin(SIZE);
  uint32_t start = micros();
  while (micros() - start < 800) {
    sck += digitalRead(SCK_PIN);
    mosi += digitalRead(MOSI_PIN);
    reads++;
  }
  finish();
  digitalWrite(CS, HIGH);
  Serial.printf("sck %d, mosi %d of %d\ndone\n", sck, mosi, reads);
}

void loop() {}
