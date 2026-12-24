#include <WiFi.h>
#include <WiFiUdp.h>
#include "esp_sleep.h"
#include "esp_timer.h"

static WiFiUDP udp;
static const uint64_t INTERVALS_US[3] = {50000ULL, 150000ULL, 300000ULL};
static const int G4_LEVELS[3] = {HIGH, LOW, HIGH};
static const int G5_LEVELS[3] = {LOW, HIGH, HIGH};

static bool send_udp(const char *msg) {
  if (!udp.beginPacket(WiFi.gatewayIP(), 9000)) {
    return false;
  }
  udp.print(msg);
  return udp.endPacket() == 1;
}

void setup() {
  pinMode(4, OUTPUT);
  pinMode(5, OUTPUT);
  digitalWrite(4, HIGH);
  digitalWrite(5, LOW);

  Serial.begin(115200);
  Serial.println("boot");

  // 1. Timer wakeup at several intervals with GPIO held and Serial after wake.
  for (int i = 0; i < 3; i++) {
    digitalWrite(4, G4_LEVELS[i]);
    digitalWrite(5, G5_LEVELS[i]);
    esp_sleep_enable_timer_wakeup(INTERVALS_US[i]);
    Serial.flush();
    int64_t t0 = esp_timer_get_time();
    esp_light_sleep_start();
    int64_t dt = esp_timer_get_time() - t0;
    esp_sleep_wakeup_cause_t cause = esp_sleep_get_wakeup_cause();
    Serial.printf(
      "wake %d cause=%d dt=%lld g4=%d g5=%d\n",
      i,
      (int)cause,
      (long long)dt,
      digitalRead(4),
      digitalRead(5)
    );
  }
  Serial.println("timer ok");
  Serial.flush();

  // 2. Wi-Fi staying associated across light sleep with post-wake UDP.
  WiFi.mode(WIFI_STA);
  WiFi.begin("orbe", "orbe-password");
  while (WiFi.status() != WL_CONNECTED) {
    delay(50);
  }
  udp.begin(9000);
  Serial.printf("ip=%s\n", WiFi.localIP().toString().c_str());
  bool pre_ok = send_udp("pre");
  Serial.printf("pre udp=%d\n", pre_ok ? 1 : 0);
  delay(20);

  const uint64_t wifi_sleeps[2] = {200000ULL, 400000ULL};
  for (int i = 0; i < 2; i++) {
    esp_sleep_enable_timer_wakeup(wifi_sleeps[i]);
    Serial.flush();
    int64_t t0 = esp_timer_get_time();
    esp_light_sleep_start();
    int64_t dt = esp_timer_get_time() - t0;
    esp_sleep_wakeup_cause_t cause = esp_sleep_get_wakeup_cause();
    bool conn = (WiFi.status() == WL_CONNECTED);
    char buf[16];
    snprintf(buf, sizeof(buf), "post%d", i);
    bool ok = send_udp(buf);
    Serial.printf(
      "wifi_wake %d cause=%d dt=%lld conn=%d udp=%d\n",
      i,
      (int)cause,
      (long long)dt,
      conn ? 1 : 0,
      ok ? 1 : 0
    );
    delay(20);
  }
  Serial.println("all ok");
  Serial.flush();
}

void loop() {
  delay(1000);
}
