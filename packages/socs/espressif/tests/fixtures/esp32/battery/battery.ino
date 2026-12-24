// A stock battery sensor. Each time the timer or the button on GPIO33 wakes it, it joins Wi-Fi,
// posts a reading that counts up in RTC memory, and goes back into deep sleep for ten seconds.
#include <HTTPClient.h>
#include <WiFi.h>

RTC_DATA_ATTR int readings;

void setup() {
  Serial.begin(115200);
  Serial.printf("wake %d by %d\n", ++readings, esp_sleep_get_wakeup_cause());
  WiFi.mode(WIFI_STA);
  WiFi.begin("orbe", "orbe-password");
  while (WiFi.status() != WL_CONNECTED) {
    delay(10);
  }
  HTTPClient http;
  http.begin("http://plain.orbe.test/readings");
  http.addHeader("Content-Type", "application/json");
  int code = http.POST("{\"reading\":" + String(readings) + "}");
  Serial.printf("post %d\n", code);
  http.end();
  Serial.flush();
  esp_sleep_enable_ext0_wakeup(GPIO_NUM_33, 0);
  esp_sleep_enable_timer_wakeup(10 * 1000000);
  esp_deep_sleep_start();
}

void loop() {}
