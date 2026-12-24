// millis(), micros(), a 1 kHz timer interrupt, a one-shot esp_timer and a pin interrupt.
#include <esp_timer.h>

volatile uint32_t ticks = 0;
volatile uint32_t edges = 0;
volatile int64_t fired = 0;

void ARDUINO_ISR_ATTR onTimer() {
  ticks = ticks + 1;
}

void ARDUINO_ISR_ATTR onEdge() {
  edges = edges + 1;
}

void onShot(void *) {
  fired = esp_timer_get_time();
}

void setup() {
  Serial.begin(115200);
  pinMode(4, INPUT_PULLUP);
  attachInterrupt(4, onEdge, FALLING);

  hw_timer_t *timer = timerBegin(1000000);
  timerAttachInterrupt(timer, &onTimer);

  esp_timer_handle_t shot;
  esp_timer_create_args_t args = {};
  args.callback = onShot;
  esp_timer_create(&args, &shot);
  int64_t start = esp_timer_get_time();
  esp_timer_start_once(shot, 2500);
  delay(10);
  Serial.printf("one shot after %lld us\n", (long long)(fired - start));

  timerAlarm(timer, 1000, true, 0);
}

void loop() {
  static uint32_t line = 0;
  uint32_t m0 = millis(), u0 = micros(), t0 = ticks;
  delay(100);
  uint32_t m1 = millis(), u1 = micros(), t1 = ticks;
  Serial.printf("%lu: %lu ms, %lu us, %lu ticks, %lu edges\n", (unsigned long)++line,
                (unsigned long)(m1 - m0), (unsigned long)(u1 - u0), (unsigned long)(t1 - t0),
                (unsigned long)edges);
}
