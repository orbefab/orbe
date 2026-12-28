// Says which app partition it runs from. From the first, it updates itself as an over-the-air
// update does, with a copy of the app it runs, and restarts.
#include <esp_ota_ops.h>

void setup() {
  Serial.begin(115200);
  const esp_partition_t *from = esp_ota_get_running_partition();
  Serial.printf("runs %s\n", from->label);
  if (strcmp(from->label, "app0") != 0) {
    return;
  }
  static uint8_t block[4096];
  const esp_partition_t *to = esp_ota_get_next_update_partition(NULL);
  esp_ota_handle_t update;
  ESP_ERROR_CHECK(esp_ota_begin(to, OTA_WITH_SEQUENTIAL_WRITES, &update));
  for (size_t at = 0; at < ESP.getSketchSize(); at += sizeof(block)) {
    ESP_ERROR_CHECK(esp_partition_read(from, at, block, sizeof(block)));
    ESP_ERROR_CHECK(esp_ota_write(update, block, sizeof(block)));
  }
  ESP_ERROR_CHECK(esp_ota_end(update));
  ESP_ERROR_CHECK(esp_ota_set_boot_partition(to));
  Serial.printf("wrote %s\n", to->label);
  Serial.flush();
  ESP.restart();
}

void loop() {
  delay(1000);
}
