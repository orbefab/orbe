// Sends runs of levels on GPIO18 with the core's RMT calls and reads runs back on GPIO4. The
// second receiver listens to GPIO18 itself, through the GPIO matrix.
#include <esp_rom_gpio.h>
#include <soc/gpio_sig_map.h>

rmt_data_t sent[200];
rmt_data_t heard[64];

void print(const char *name, bool done, size_t count) {
  Serial.printf("%s %d, %u:", name, done, (unsigned)count);
  for (size_t i = 0; i < count && i < 6; i++) {
    Serial.printf(" %d/%u %d/%u", heard[i].level0, heard[i].duration0, heard[i].level1, heard[i].duration1);
  }
  Serial.println();
}

void setup() {
  Serial.begin(115200);
  // Longer than the UART's FIFO, so the print waits for its interrupt.
  for (int i = 0; i < 40; i++) Serial.printf("%d ", i * 111);
  Serial.println("\nThe quick brown fox jumps over the lazy dog, then does it again, and again, "
                 "until the line is well past the 128 bytes that the UART holds by itself.");
  rmtInit(18, RMT_TX_MODE, RMT_MEM_NUM_BLOCKS_1, 1000000);
  rmtInit(4, RMT_RX_MODE, RMT_MEM_NUM_BLOCKS_1, 1000000);

  // 200 symbols of 5 to 104 us high and 10 us low, which fill the memory three times over.
  for (int i = 0; i < 200; i++) {
    sent[i] = {(uint32_t)(5 + i / 2), 1, 10, 0};
  }
  rmtSetEOT(18, 1);
  bool all = rmtWrite(18, sent, 200, RMT_WAIT_FOR_EVER);
  rmtSetEOT(18, 0);
  Serial.printf("sent %d\n", all);

  // The same two symbols again and again.
  sent[0] = {100, 1, 50, 0};
  sent[1] = {20, 1, 30, 0};
  rmtWriteLooping(18, sent, 2);
  delay(5);
  rmtDeinit(18);
  rmtInit(18, RMT_TX_MODE, RMT_MEM_NUM_BLOCKS_1, 1000000);
  Serial.println("looped");

  // What arrives on GPIO4: a run with a 2 us spike in it, first without the filter and then with.
  rmtSetRxMaxThreshold(4, 3000);
  size_t count = 64;
  bool done = rmtRead(4, heard, &count, 200);
  print("plain", done, count);
  rmtSetRxMinThreshold(4, 3);
  count = 64;
  done = rmtRead(4, heard, &count, 200);
  print("filtered", done, count);

  // GPIO4's channel, which is the second, now listens to GPIO18.
  rmtSetRxMinThreshold(4, 0);
  esp_rom_gpio_connect_in_signal(18, RMT_SIG_IN1_IDX, false);
  gpio_input_enable(GPIO_NUM_18);
  count = 64;
  rmtReadAsync(4, heard, &count);
  sent[2] = {7, 1, 9, 0};
  rmtWrite(18, sent, 3, RMT_WAIT_FOR_EVER);
  while (!rmtReceiveCompleted(4)) delay(1);
  print("own", true, count);
  Serial.println("done");
  Serial.flush();

  // A write on the channel a loop just left, which panics on a board too:
  // https://github.com/espressif/arduino-esp32/issues/11281
  rmtWriteLooping(18, sent, 2);
  delay(5);
  rmtWriteLooping(18, NULL, 0);
  delay(5);
  rmtWrite(18, sent, 3, RMT_WAIT_FOR_EVER);
}

void loop() {}
