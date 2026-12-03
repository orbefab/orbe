// Verifies octal PSRAM detection, size, free heap, and ps_malloc write/readback under
// Arduino-ESP32 with PSRAM=opi.
void setup()
{
  Serial.begin(115200);
}

void loop()
{
  static bool done;
  if (!done) {
    done = true;
    const int found = psramFound() ? 1 : 0;
    const uint32_t size = ESP.getPsramSize();
    const uint32_t free_psram = ESP.getFreePsram();
    Serial.printf("psramFound %d size %lu free %lu\n",
                  found,
                  (unsigned long)size,
                  (unsigned long)free_psram);

    uint32_t *buf = (uint32_t *)ps_malloc(65536u);
    uint32_t errors = 0;
    if (!buf) {
      errors = 1;
    } else {
      for (uint32_t i = 0; i < 16384u; i++) {
        buf[i] = (i * 2654435761u) ^ 0x5A5AA5A5u;
      }
      for (uint32_t i = 0; i < 16384u; i++) {
        if (buf[i] != ((i * 2654435761u) ^ 0x5A5AA5A5u)) {
          errors++;
        }
      }
      free(buf);
    }
    Serial.printf("alloc_check bytes 65536 errors %lu\n", (unsigned long)errors);
    Serial.printf("ARDUINO PSRAM DONE\n");
  }
  delay(100);
}
