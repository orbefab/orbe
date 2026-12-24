// Runs FreeRTOS on both cores: tasks, queues, mutexes, notifications, event groups, software
// timers, the hardware timer and esp_timer. Every line is a count, so it does not depend on speed.
#include <esp_timer.h>
#include <freertos/event_groups.h>
#include <freertos/stream_buffer.h>
#include <freertos/timers.h>

QueueHandle_t queue;
SemaphoreHandle_t mutex, finished;
EventGroupHandle_t events;
StreamBufferHandle_t stream;
portMUX_TYPE spin = portMUX_INITIALIZER_UNLOCKED;
volatile uint32_t locked, spun, atomic, ticks;
TaskHandle_t waiter;

void count(void *) {
  for (int i = 0; i < 2000; i++) {
    xSemaphoreTake(mutex, portMAX_DELAY);
    locked = locked + 1;
    xSemaphoreGive(mutex);
    portENTER_CRITICAL(&spin);
    spun = spun + 1;
    portEXIT_CRITICAL(&spin);
    __atomic_fetch_add(&atomic, 1, __ATOMIC_SEQ_CST);
  }
  xSemaphoreGive(finished);
  vTaskDelete(NULL);
}

void send(void *) {
  for (uint32_t i = 1; i <= 500; i++) xQueueSend(queue, &i, portMAX_DELAY);
  xEventGroupSetBits(events, 1 << xPortGetCoreID());
  xStreamBufferSend(stream, "through a stream", 16, portMAX_DELAY);
  vTaskDelete(NULL);
}

void wait(void *) {
  uint32_t total = 0, value;
  while (total < 10) {
    xTaskNotifyWait(0, UINT32_MAX, &value, portMAX_DELAY);
    total += value;
    xTaskNotifyGive((TaskHandle_t)xTaskGetHandle("loopTask"));
  }
  xSemaphoreGive(finished);
  vTaskDelete(NULL);
}

void floats(void *out) {
  float sum = 0;
  for (int i = 1; i <= 3000; i++) {
    sum += 1.0f / i;
    if (i % 100 == 0) taskYIELD();
  }
  *(float *)out = sum;
  xSemaphoreGive(finished);
  vTaskDelete(NULL);
}

void ARDUINO_ISR_ATTR tick() { ticks = ticks + 1; }

void setup() {
  Serial.begin(115200);
  mutex = xSemaphoreCreateMutex();
  finished = xSemaphoreCreateCounting(8, 0);
  queue = xQueueCreate(4, sizeof(uint32_t));
  events = xEventGroupCreate();
  stream = xStreamBufferCreate(32, 16);
  Serial.printf("setup runs on core %d at priority %u of %d, %d ticks a second\n", xPortGetCoreID(),
                uxTaskPriorityGet(NULL), configMAX_PRIORITIES, configTICK_RATE_HZ);

  for (int core = 0; core < 2; core++) xTaskCreatePinnedToCore(count, "count", 3072, NULL, 1, NULL, core);
  for (int i = 0; i < 2; i++) xSemaphoreTake(finished, portMAX_DELAY);
  Serial.printf("two cores counted: mutex %lu, spinlock %lu, atomic %lu\n", (unsigned long)locked, (unsigned long)spun, (unsigned long)atomic);

  uint32_t sum = 0, value;
  xTaskCreatePinnedToCore(send, "send", 3072, NULL, 2, NULL, 0);
  for (int i = 0; i < 500; i++) {
    xQueueReceive(queue, &value, portMAX_DELAY);
    sum += value;
  }
  Serial.printf("a queue between cores: sum %lu\n", (unsigned long)sum);
  Serial.printf("event bits %02lx\n", (unsigned long)xEventGroupWaitBits(events, 1, pdTRUE, pdTRUE, 1000));
  char text[17] = "";
  size_t got = xStreamBufferReceive(stream, text, 16, 1000);
  Serial.printf("%u bytes %s\n", got, text);

  xTaskCreatePinnedToCore(wait, "wait", 3072, NULL, 3, &waiter, 0);
  for (int i = 0; i < 5; i++) {
    xTaskNotify(waiter, 2, eSetValueWithOverwrite);
    ulTaskNotifyTake(pdTRUE, 1000);
  }
  Serial.printf("notified: %s\n", xSemaphoreTake(finished, 1000) ? "yes" : "no");

  float sums[4];
  for (int i = 0; i < 4; i++) xTaskCreatePinnedToCore(floats, "floats", 3072, &sums[i], 1, NULL, i & 1);
  for (int i = 0; i < 4; i++) xSemaphoreTake(finished, portMAX_DELAY);
  Serial.printf("four tasks share two FPUs: %.6f %.6f %.6f %.6f\n", sums[0], sums[1], sums[2], sums[3]);

  static volatile int soft = 0;
  TimerHandle_t repeating = xTimerCreate("soft", 10, pdTRUE, NULL, [](TimerHandle_t t) { if (++soft == 5) xTimerStop(t, 0); });
  xTimerStart(repeating, 0);
  delay(150);
  Serial.printf("a software timer that stops itself: %d\n", soft);

  // The alarm is set before the counter starts, which QEMU needs to see it.
  hw_timer_t *timer = timerBegin(1000000);
  timerStop(timer);
  timerWrite(timer, 0);
  timerAttachInterrupt(timer, tick);
  timerAlarm(timer, 2000, true, 0);
  timerStart(timer);
  while (ticks < 10) delay(1);
  timerEnd(timer);
  Serial.println("a hardware timer rang ten times");

  static volatile int fired = 0;
  esp_timer_handle_t handle;
  esp_timer_create_args_t args = {};
  args.callback = [](void *) { fired = fired + 1; };
  args.name = "once";
  esp_timer_create(&args, &handle);
  esp_timer_start_once(handle, 3000);
  delay(50);
  esp_timer_start_periodic(handle, 5000);
  while (fired < 5) delay(1);
  esp_timer_stop(handle);
  Serial.printf("esp_timer: %d\n", fired);

  int64_t start = esp_timer_get_time();
  TickType_t before = xTaskGetTickCount();
  delay(100);
  int64_t took = esp_timer_get_time() - start;
  Serial.printf("delay(100) is %s and %lu ticks\n", took > 98000 && took < 130000 ? "about 100 ms" : "off",
                (unsigned long)min<TickType_t>(xTaskGetTickCount() - before, 100));
  Serial.println("done");
}

void loop() {
  delay(1000);
}
