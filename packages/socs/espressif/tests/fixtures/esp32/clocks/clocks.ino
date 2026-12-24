// Core 1 goes to sleep while core 0 runs on for 400 us, and then core 0 slows the CPU clock.
volatile uint32_t passes;
TaskHandle_t worker;

void spin(uint32_t cycles) {
  uint32_t from = ESP.getCycleCount();
  while (ESP.getCycleCount() - from < cycles) passes = passes + 1;
}

void work(void *) {
  for (;;) {
    ulTaskNotifyTake(pdTRUE, portMAX_DELAY);
    spin(240 * 700);
    setCpuFrequencyMhz(80);
  }
}

void setup() {
  Serial.begin(115200);
  xTaskCreatePinnedToCore(work, "work", 2048, NULL, 1, &worker, 0);
  delay(5);
  for (int round = 0; round < 3; round++) {
    setCpuFrequencyMhz(240);
    TickType_t tick = xTaskGetTickCount();
    while (xTaskGetTickCount() == tick) {
    }
    xTaskNotifyGive(worker);
    spin(240 * 300);
    delay(6);
  }
  Serial.println("slept");
}

void loop() {
  delay(100);
}
