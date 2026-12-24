// Ends RMT receivers on a pin that idles high: before anything arrives and in the middle of a run,
// alone and beside a channel that keeps the block's clock on. Then uses the pin again.
rmt_data_t heard[64];
size_t count;

void listen() {
  pinMode(4, INPUT_PULLUP);
  rmtInit(4, RMT_RX_MODE, RMT_MEM_NUM_BLOCKS_1, 1000000);
  rmtSetRxMaxThreshold(4, 3000);
  count = 64;
}

// Waits until the pin has been low, so a run is under way.
void run() {
  rmtReadAsync(4, heard, &count);
  while (digitalRead(4)) {}
}

void setup() {
  Serial.begin(115200);
  for (int beside = 0; beside < 2; beside++) {
    if (beside) rmtInit(5, RMT_TX_MODE, RMT_MEM_NUM_BLOCKS_1, 1000000);
    listen();
    bool read = rmtRead(4, heard, &count, 20);
    Serial.printf("idle: %d %d\n", read, rmtDeinit(4));
    listen();
    run();
    Serial.printf("inside a run: %d\n", rmtDeinit(4));
  }
  // The channel sends on another clock while the last run would still go on.
  Serial.printf("sends: %d", rmtInit(4, RMT_TX_MODE, RMT_MEM_NUM_BLOCKS_1, 10000000));
  heard[0] = {100, 1, 200, 0};
  Serial.printf(" %d %d\n", rmtWrite(4, heard, 1, RMT_WAIT_FOR_EVER), rmtDeinit(4));
  listen();
  bool read = rmtRead(4, heard, &count, 200);
  Serial.printf("read %d, %u: %d/%u %d/%u\n", read, (unsigned)count, heard[0].level0,
                heard[0].duration0, heard[0].level1, heard[0].duration1);
}

void loop() {}
