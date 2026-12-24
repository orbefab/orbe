// Uses the flash: every type NVS holds, a file system, raw partitions and an update that boots
// from the other app slot and is then rolled back. It restarts itself three times.
#include <LittleFS.h>
#include <Preferences.h>
#include <esp_image_format.h>
#include <esp_ota_ops.h>
#include <esp_system.h>
#include <nvs_flash.h>

Preferences prefs;

// Keeps a new app waiting for the sketch's word, which Arduino gives by itself otherwise.
extern "C" bool verifyRollbackLater() { return true; }

void partitions() {
  esp_partition_iterator_t it = esp_partition_find(ESP_PARTITION_TYPE_ANY, ESP_PARTITION_SUBTYPE_ANY, NULL);
  for (; it; it = esp_partition_next(it)) {
    const esp_partition_t *p = esp_partition_get(it);
    Serial.printf("%-9s type %d.%02x at %06lx, %lu bytes\n", p->label, p->type, p->subtype, (unsigned long)p->address, (unsigned long)p->size);
  }
}

void values() {
  prefs.putChar("i8", -5); prefs.putUShort("u16", 65535); prefs.putInt("i32", INT32_MIN);
  prefs.putULong64("u64", 0x123456789abcdefULL); prefs.putFloat("f", 0.1f); prefs.putDouble("d", 1e-300);
  prefs.putBool("b", true); prefs.putString("s", "text that stays");
  uint8_t blob[600];
  for (int i = 0; i < 600; i++) blob[i] = i * 7;
  prefs.putBytes("blob", blob, sizeof blob);
  prefs.putInt("gone", 1);
  prefs.remove("gone");
  for (int i = 0; i < 30; i++) { blob[0] = i; prefs.putBytes("often", blob, sizeof blob); }  // fills NVS, so it erases pages
}

void readValues() {
  uint8_t blob[600];
  size_t length = prefs.getBytes("blob", blob, sizeof blob);
  uint32_t sum = 0;
  for (size_t i = 0; i < length; i++) sum = sum * 31 + blob[i];
  Serial.printf("%d %u %ld %llx %.9g %.17g %d %s\n", prefs.getChar("i8"), prefs.getUShort("u16"), (long)prefs.getInt("i32"),
                prefs.getULong64("u64"), prefs.getFloat("f"), prefs.getDouble("d"), prefs.getBool("b"), prefs.getString("s").c_str());
  Serial.printf("blob %u %08lx, gone %d, often %u, free %u\n", length, (unsigned long)sum, prefs.isKey("gone"), prefs.getBytesLength("often"), prefs.freeEntries());
}

void files() {
  Serial.printf("mounts: %d\n", LittleFS.begin(true));
  LittleFS.mkdir("/dir");
  for (int i = 0; i < 5; i++) {
    File f = LittleFS.open("/dir/" + String(i), "w");
    for (int j = 0; j <= i * 300; j++) f.write((uint8_t)(i + j));
  }
  LittleFS.remove("/dir/2");
  LittleFS.rename("/dir/3", "/three");
  File f = LittleFS.open("/dir/1", "a");
  f.print("more");
}

void list(const char *path) {
  File dir = LittleFS.open(path);
  while (File f = dir.openNextFile()) {
    uint32_t sum = 0;
    if (f.isDirectory()) { Serial.printf("%s/\n", f.path()); list(f.path()); continue; }
    size_t size = f.size();
    while (f.available()) sum = sum * 31 + f.read();
    Serial.printf("%s %u %08lx\n", f.path(), size, (unsigned long)sum);
  }
}

// Copies the running app to the other slot and boots from it.
void update() {
  const esp_partition_t *from = esp_ota_get_running_partition(), *to = esp_ota_get_next_update_partition(NULL);
  esp_image_metadata_t image;
  esp_partition_pos_t pos = {from->address, from->size};
  esp_image_verify(ESP_IMAGE_VERIFY_SILENT, &pos, &image);
  esp_ota_handle_t ota;
  Serial.printf("begin %s\n", esp_err_to_name(esp_ota_begin(to, OTA_WITH_SEQUENTIAL_WRITES, &ota)));
  static uint8_t block[4096];
  for (uint32_t at = 0; at < image.image_len; at += sizeof block) {
    esp_partition_read(from, at, block, sizeof block);
    esp_ota_write(ota, block, min<uint32_t>(sizeof block, image.image_len - at));
  }
  Serial.printf("end %s, ", esp_err_to_name(esp_ota_end(ota)));
  Serial.printf("boot %s\n", esp_err_to_name(esp_ota_set_boot_partition(to)));
}

void setup() {
  Serial.begin(115200);
  prefs.begin("test");
  int boot = prefs.getInt("boot", 0);
  esp_ota_img_states_t state = ESP_OTA_IMG_UNDEFINED;
  const esp_partition_t *running = esp_ota_get_running_partition();
  esp_ota_get_state_partition(running, &state);
  Serial.printf("boot %d from %s, state %x, reason %d\n", boot, running->label, state, esp_reset_reason());
  prefs.putInt("boot", boot + 1);
  switch (boot) {
    case 0: partitions(); values(); readValues(); files(); list("/"); Serial.flush(); ESP.restart();
    case 1: readValues(); LittleFS.begin(); list("/"); update(); Serial.flush(); ESP.restart();
    // The new app says nothing about itself, so the bootloader goes back at the next reset.
    case 2: Serial.println("the new app stays silent"); Serial.flush(); ESP.restart();
    case 3: {
      const esp_partition_t *bad = esp_ota_get_last_invalid_partition();
      Serial.printf("rolled back from %s\ndone\n", bad ? bad->label : "nothing");
    }
  }
}

void loop() {
  delay(1000);
}
