// Goes wrong in one way for each letter it hears, or uses a part of the chip.
#include <esp32/ulp.h>
#include <esp_flash.h>
#include <esp_partition.h>
#include <esp_sleep.h>
#include <esp_system.h>
#include <hal/wdt_hal.h>
#include <mbedtls/sha256.h>

const esp_partition_t *spiffs() {
  return esp_partition_find_first(ESP_PARTITION_TYPE_DATA, ESP_PARTITION_SUBTYPE_DATA_SPIFFS, NULL);
}

void recurse(volatile int depth) {
  volatile uint8_t frame[128];
  for (int i = 0; i < 128; i++) frame[i] = depth + i;
  if (depth < 100) recurse(depth + 1);
}

void deep(void *) {
  recurse(0);
  vTaskDelete(NULL);
}

// The RTC watchdog resets the system 5 ms into the erase of a sector.
void cutErase() {
  uint32_t word = 0x12345678;
  esp_flash_erase_region(NULL, spiffs()->address, 4096);
  esp_flash_write(NULL, &word, spiffs()->address, 4);
  static wdt_hal_context_t dog = RWDT_HAL_CONTEXT_DEFAULT();
  wdt_hal_write_protect_disable(&dog);
  wdt_hal_config_stage(&dog, WDT_STAGE0, 750, WDT_STAGE_ACTION_RESET_SYSTEM);
  wdt_hal_enable(&dog);
  wdt_hal_write_protect_enable(&dog);
  esp_flash_erase_region(NULL, spiffs()->address, 4096);
}

void hash() {
  uint8_t sum[32];
  mbedtls_sha256((const uint8_t *)"abc", 3, sum, 0);
  Serial.printf("sha256 %02x%02x%02x%02x\n", sum[0], sum[1], sum[2], sum[3]);
}

void setup() {
  Serial.begin(115200);
  uint32_t word;
  esp_flash_read(NULL, &word, spiffs()->address, 4);
  Serial.printf("ready %d %08lx\n", esp_reset_reason(), (unsigned long)word);
}

void loop() {
  int letter = Serial.read();
  switch (letter) {
    case 'f': pinMode(6, OUTPUT); break;
    case 'F': pinMode(9, INPUT); break;
    case 'r': Serial.printf("GPIO11 %d\n", digitalRead(11)); break;
    case 's': xTaskCreatePinnedToCore(deep, "deep", 1024, NULL, 2, NULL, 1); break;
    case 'e': cutErase(); break;
    case 'h': hash(); break;
    case 'u': ulp_run(0); break;
    case 'z': esp_sleep_enable_timer_wakeup(100000); esp_deep_sleep_start(); break;
    case 'Z': esp_deep_sleep_start(); break;
    case 'm': esp_sleep_pd_config(ESP_PD_DOMAIN_RTC_SLOW_MEM, ESP_PD_OPTION_OFF); esp_deep_sleep(100000); break;
    case 'l': esp_sleep_enable_timer_wakeup(100000); esp_light_sleep_start(); break;
    case 't': Serial.println(touchRead(32)); break;
    case 'T': Serial.println(touchRead(33)); break;
    default: delay(1); return;
  }
  Serial.printf("%c done\n", letter);
}
