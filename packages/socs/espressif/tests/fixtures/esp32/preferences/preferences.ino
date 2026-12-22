// Counts its starts in flash, and restarts itself until the third.
#include <Preferences.h>

Preferences prefs;

void setup() {
  Serial.begin(115200);
  prefs.begin("orbe", false);
  uint32_t boots = prefs.getUInt("boots", 0) + 1;
  prefs.putUInt("boots", boots);
  String note = prefs.getString("note", "none");
  prefs.putString("note", "start " + String(boots));
  prefs.end();
  Serial.printf("boots %lu, note was %s\n", (unsigned long)boots, note.c_str());
  if (boots < 3) {
    Serial.flush();
    ESP.restart();
  }
}

void loop() {
  delay(1000);
}
