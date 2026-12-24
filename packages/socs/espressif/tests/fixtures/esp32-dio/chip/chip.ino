// Prints what the chip says about itself: its eFuses, clocks and memory, and how it reads its own
// registers on each core.
#include <esp_chip_info.h>
#include <esp_flash.h>
#include <esp_mac.h>
#include <esp_efuse.h>
#include <esp_cpu.h>
#include <esp_heap_caps.h>
#include <esp_private/esp_clk.h>
#include <esp_system.h>
#include <soc/soc.h>

volatile uint32_t ids[2];
SemaphoreHandle_t answered;

void id(void *) {
  uint32_t prid;
  asm volatile("rsr.prid %0" : "=a"(prid));
  ids[xPortGetCoreID()] = prid;
  xSemaphoreGive(answered);
  vTaskDelete(NULL);
}

void setup() {
  Serial.begin(115200);
  esp_chip_info_t info;
  esp_chip_info(&info);
  Serial.printf("%s, revision %u, %u cores, features %lx\n", ESP.getChipModel(), info.revision, info.cores, (unsigned long)info.features);
  uint8_t mac[8];
  for (auto type : {ESP_MAC_WIFI_STA, ESP_MAC_WIFI_SOFTAP, ESP_MAC_BT, ESP_MAC_ETH, ESP_MAC_BASE}) {
    esp_read_mac(mac, type);
    Serial.printf("mac %d %02x:%02x:%02x:%02x:%02x:%02x\n", type, mac[0], mac[1], mac[2], mac[3], mac[4], mac[5]);
  }
  Serial.printf("package %lu, block 0", (unsigned long)esp_efuse_get_pkg_ver());
  for (int i = 0; i < 7; i++) Serial.printf(" %08lx", (unsigned long)REG_READ(DR_REG_EFUSE_BASE + 4 * i));
  Serial.println();
  Serial.printf("cpu %lu MHz, apb %lu, crystal %lu, ", (unsigned long)getCpuFrequencyMhz(), (unsigned long)getApbFrequency(), (unsigned long)getXtalFrequencyMhz());
  Serial.printf("slow clock %s\n", esp_clk_slowclk_cal_get() ? "measured" : "not measured");
  for (uint32_t mhz : {160, 80, 240}) {
    setCpuFrequencyMhz(mhz);
    uint32_t start = ESP.getCycleCount();
    uint32_t end = micros() + 1000;
    while ((int32_t)(micros() - end) < 0) {}
    uint32_t cycles = (ESP.getCycleCount() - start) / 1000;
    Serial.printf("%lu MHz counts %s\n", (unsigned long)mhz, cycles >= mhz && cycles <= mhz + mhz / 5 ? "right" : String(cycles).c_str());
  }
  uint32_t flash;
  esp_flash_get_size(NULL, &flash);
  Serial.printf("flash %lu, mode %u, speed %lu, ram %lu, psram %lu\n", (unsigned long)flash, ESP.getFlashChipMode(),
                (unsigned long)ESP.getFlashChipSpeed(), (unsigned long)ESP.getHeapSize(), (unsigned long)ESP.getPsramSize());
  for (uint32_t caps : {MALLOC_CAP_8BIT, MALLOC_CAP_32BIT, MALLOC_CAP_DMA, MALLOC_CAP_EXEC})
    Serial.printf("heap %04lx: %u, largest %u\n", (unsigned long)caps, heap_caps_get_free_size((uint32_t)caps), heap_caps_get_largest_free_block((uint32_t)caps));
  answered = xSemaphoreCreateCounting(2, 0);
  for (int core = 0; core < 2; core++) xTaskCreatePinnedToCore(id, "id", 2048, NULL, 1, NULL, core);
  for (int core = 0; core < 2; core++) xSemaphoreTake(answered, portMAX_DELAY);
  Serial.printf("cores %04lx %04lx\n", (unsigned long)ids[0], (unsigned long)ids[1]);
  Serial.println("done");
}

void loop() {
  delay(1000);
}
