// Wakes every ten minutes, reads a GY-BME280-3.3, posts the reading over Wi-Fi and goes back to
// deep sleep. A wake starts the sketch from the top, so everything happens in setup().
#include <WiFi.h>
#include <HTTPClient.h>
#include <Wire.h>
#include <Adafruit_BME280.h>

const char *ssid = "orbe-lab";
const char *password = "breadboard";
const char *url = "http://api.orbe.test/readings";

const int sdaPin = 32;
const int sclPin = 33;
const uint64_t sleepSeconds = 600;

RTC_DATA_ATTR int count = 0;  // RTC memory keeps its value through deep sleep

Adafruit_BME280 bme;

bool joinWifi() {
  WiFi.mode(WIFI_STA);
  WiFi.begin(ssid, password);
  unsigned long start = millis();
  while (WiFi.status() != WL_CONNECTED) {
    if (millis() - start > 10000) return false;  // sleep and try again at the next wake
    delay(50);
  }
  return true;
}

void setup() {
  Serial.begin(115200);
  bool timer = esp_sleep_get_wakeup_cause() == ESP_SLEEP_WAKEUP_TIMER;
  const char *wake = timer ? "timer" : "power-on";
  count++;
  Serial.printf("wake %d, %s\n", count, wake);

  Wire.begin(sdaPin, sclPin);
  if (!bme.begin(0x76)) {
    Serial.println("no BME280");
  } else {
    // In forced mode the sensor measures once and sleeps until it is asked again.
    bme.setSampling(Adafruit_BME280::MODE_FORCED);
    bme.takeForcedMeasurement();
    char body[80];
    snprintf(body, sizeof(body), "{\"temp\":%.1f,\"humidity\":%.0f,\"wake\":\"%s\",\"count\":%d}",
             bme.readTemperature(), bme.readHumidity(), wake, count);
    if (joinWifi()) {
      HTTPClient http;
      http.begin(url);
      http.addHeader("Content-Type", "application/json");
      Serial.printf("POST %d %s\n", http.POST(body), body);
      http.end();
    } else {
      Serial.println("no Wi-Fi");
    }
  }

  Serial.println("sleep");
  Serial.flush();
  esp_sleep_enable_timer_wakeup(sleepSeconds * 1000000ULL);
  esp_deep_sleep_start();
}

void loop() {}
