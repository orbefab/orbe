// Prints the size and the ID of the flash as the core and ESP-IDF read them. Then it writes the last
// 4 KB of the data partition at the end of a 32 MB flash, reads it back, and starts again to read
// it once more.
#include <esp_flash.h>
#include <esp_partition.h>

const uint32_t SECTOR = 4096;

void setup() {
  Serial.begin(115200);
  uint32_t id = 0, size = 0;
  esp_flash_read_id(NULL, &id);
  esp_flash_get_size(NULL, &size);
  Serial.printf("id %06lx, %lu MB, %lu MB\n", id, ESP.getFlashChipSize() >> 20, size >> 20);

  const esp_partition_t *data = esp_partition_find_first(
      ESP_PARTITION_TYPE_DATA, ESP_PARTITION_SUBTYPE_ANY, "spiffs");
  if (data == NULL) {
    Serial.println("no data partition");
    return;
  }
  uint32_t end = data->size - SECTOR;
  char text[32] = {};
  esp_partition_read(data, end, text, sizeof text);
  if (strcmp(text, "kept past 16 MB") == 0) {
    Serial.printf("found at %08lx: %s\n", data->address + end, text);
    return;
  }
  Serial.printf("blank at %08lx\n", data->address + end);
  strcpy(text, "kept past 16 MB");
  ESP_ERROR_CHECK(esp_partition_erase_range(data, end, SECTOR));
  ESP_ERROR_CHECK(esp_partition_write(data, end, text, sizeof text));
  Serial.println("written");
  Serial.flush();
  ESP.restart();
}

void loop() {}
