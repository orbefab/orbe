// Sends and reads long blocks with ESP-IDF's SPI driver and its DMA, on the pins IO_MUX gives the
// bus and on others.
#include <driver/spi_master.h>

const int SIZE = 6000;
uint8_t *out, *in;
volatile int ended;

void IRAM_ATTR end(spi_transaction_t *) { ended = ended + 1; }

spi_device_handle_t open(spi_host_device_t host, int sck, int miso, int mosi, int cs, int hz, int flags) {
  spi_bus_config_t bus = {};
  bus.sclk_io_num = sck;
  bus.miso_io_num = miso;
  bus.mosi_io_num = mosi;
  bus.quadwp_io_num = bus.quadhd_io_num = -1;
  bus.max_transfer_sz = SIZE;
  static bool begun[3];
  if (!begun[host]) spi_bus_initialize(host, &bus, SPI_DMA_CH_AUTO);
  begun[host] = true;
  spi_device_interface_config_t config = {};
  config.clock_speed_hz = hz;
  config.spics_io_num = cs;
  config.queue_size = 4;
  config.flags = flags;
  config.post_cb = end;
  spi_device_handle_t device;
  Serial.printf("open: %d\n", spi_bus_add_device(host, &config, &device));
  return device;
}

void send(const char *what, spi_device_handle_t device, int count, bool reads) {
  memset(in, 0, SIZE);
  spi_transaction_t block = {};
  block.length = 8 * count;
  block.tx_buffer = out;
  block.rx_buffer = reads ? in : NULL;
  int queued = spi_device_queue_trans(device, &block, portMAX_DELAY);
  int spins = 0;
  while (ended == 0) spins++;
  ended = 0;
  spi_transaction_t *done;
  int got = spi_device_get_trans_result(device, &done, portMAX_DELAY);
  int right = 0;
  for (int i = 0; i < count; i++) right += in[i] == (i ? out[i - 1] : 0x5a);
  Serial.printf("%s: %d %d, ", what, queued, got);
  if (reads) Serial.printf("%d right, ", right);
  Serial.println(spins > 100 ? "beside the loop" : "at once");
}

void read(const char *what, spi_device_handle_t device, int dummy) {
  spi_transaction_ext_t read = {};
  read.base.flags = SPI_TRANS_VARIABLE_CMD | SPI_TRANS_VARIABLE_ADDR | SPI_TRANS_VARIABLE_DUMMY | SPI_TRANS_USE_RXDATA;
  read.base.cmd = 0x9f;
  read.base.addr = 0x123456;
  read.base.rxlength = 32;
  read.command_bits = 8;
  read.address_bits = 24;
  read.dummy_bits = dummy;
  int error = spi_device_polling_transmit(device, &read.base);
  uint8_t *data = read.base.rx_data;
  Serial.printf("%s: %d %02x %02x %02x %02x\n", what, error, data[0], data[1], data[2], data[3]);
}

// Two transfers with CS low from the first to the end of the second, as a display's command and what
// it answers are.
void chain(spi_device_handle_t device) {
  spi_device_acquire_bus(device, portMAX_DELAY);
  spi_transaction_t first = {}, last = {};
  first.flags = SPI_TRANS_CS_KEEP_ACTIVE | SPI_TRANS_USE_TXDATA | SPI_TRANS_USE_RXDATA;
  last.flags = SPI_TRANS_USE_TXDATA | SPI_TRANS_USE_RXDATA;
  first.length = last.length = 32;
  for (int i = 0; i < 4; i++) {
    first.tx_data[i] = 0x11 * (i + 1);
    last.tx_data[i] = 0x11 * (i + 5);
  }
  spi_device_transmit(device, &first);
  spi_device_transmit(device, &last);
  spi_device_release_bus(device);
  uint8_t *a = first.rx_data, *b = last.rx_data;
  Serial.printf("chain: %02x %02x %02x %02x, %02x %02x %02x %02x\n", a[0], a[1], a[2], a[3], b[0], b[1], b[2], b[3]);
}

void setup() {
  Serial.begin(115200);
  out = (uint8_t *)heap_caps_malloc(SIZE, MALLOC_CAP_DMA);
  in = (uint8_t *)heap_caps_malloc(SIZE, MALLOC_CAP_DMA);
  for (int i = 0; i < SIZE; i++) out[i] = i * 7 + (i >> 8);

  spi_device_handle_t direct = open(SPI2_HOST, 14, 12, 13, 15, 40000000, 0);
  send("40 MHz on its own pins", direct, 5000, true);
  send("with no read", direct, 6000, false);

  // A command, an address and a dummy phase before a read. At 40 MHz the driver adds a clock of its
  // own before a read on these pins.
  read("read", open(SPI3_HOST, 25, 26, 27, 33, 10000000, SPI_DEVICE_HALFDUPLEX), 8);
  read("at 40 MHz", open(SPI3_HOST, 25, 26, 27, 32, 40000000, SPI_DEVICE_HALFDUPLEX), 0);
  chain(direct);
  Serial.println("done");
}

void loop() {}
