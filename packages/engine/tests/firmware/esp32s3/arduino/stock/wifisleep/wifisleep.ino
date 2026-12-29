// Joins its network, dims an LED on GPIO4, then sleeps for a second, as a battery sensor does.
#include <WiFi.h>

RTC_DATA_ATTR int boots;

void setup() {
  Serial.begin(115200);
  Serial.printf("boot %d, reset %d, cause %d\n", ++boots, esp_reset_reason(), esp_sleep_get_wakeup_cause());
  analogWrite(4, 128);
  WiFi.begin("orbe", "orbe-password");
  while (WiFi.status() != WL_CONNECTED) {
    delay(10);
  }
  Serial.printf("ip %s\n", WiFi.localIP().toString().c_str());
  Serial.flush();
  ESP.deepSleep(1000000);
}

void loop() {}
