// Resets itself each way a sketch can, and prints the cause it finds after each. The step lives
// in RTC memory. The last reset is the RTC watchdog's, which resets the RTC too.
#include <esp_system.h>
#include <esp_task_wdt.h>
#include <hal/wdt_hal.h>

RTC_NOINIT_ATTR uint32_t step;

const char *name(esp_reset_reason_t reason) {
  switch (reason) {
    case ESP_RST_POWERON: return "power on";
    case ESP_RST_SW: return "software";
    case ESP_RST_PANIC: return "panic";
    case ESP_RST_INT_WDT: return "interrupt watchdog";
    case ESP_RST_TASK_WDT: return "task watchdog";
    case ESP_RST_WDT: return "other watchdog";
    default: return "other";
  }
}

// A watchdog of the hardware left to run out, with stage 0 as the reset.
void runOut(wdt_inst_t which, uint32_t ticks, wdt_stage_action_t action) {
  static wdt_hal_context_t dog;
  if (which == WDT_RWDT) {
    dog = RWDT_HAL_CONTEXT_DEFAULT();
  } else {
    wdt_hal_init(&dog, which, 40000, false);
  }
  wdt_hal_write_protect_disable(&dog);
  wdt_hal_config_stage(&dog, WDT_STAGE0, ticks, action);
  wdt_hal_enable(&dog);
  wdt_hal_write_protect_enable(&dog);
}

void setup() {
  Serial.begin(115200);
  esp_reset_reason_t reason = esp_reset_reason();
  if (reason == ESP_RST_POWERON) {
    step = 0;
  }
  Serial.printf("step %lu: %s\n", (unsigned long)step, name(reason));
  Serial.flush();
  if (reason == ESP_RST_WDT) {
    Serial.println("done");
    return;
  }
  switch (step++) {
    case 0: ESP.restart();
    case 1: *(volatile int *)0 = 1;
    case 2: portDISABLE_INTERRUPTS(); while (true) {}
    // IDF's task watchdog runs on this one, and its idle task would feed it.
    case 3: esp_task_wdt_deinit(); runOut(WDT_MWDT0, 200, WDT_STAGE_ACTION_RESET_SYSTEM); break;
    case 4: runOut(WDT_RWDT, 15000, WDT_STAGE_ACTION_RESET_RTC);
  }
}

void loop() {
  delay(1000);
}
