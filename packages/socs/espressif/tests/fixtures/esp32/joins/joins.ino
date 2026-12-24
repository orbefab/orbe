// Joins that fail and one that holds: a network that is not there, a wrong password, then the
// right one. It prints why each ended, and each time the network goes and comes after that.
#include <WiFi.h>

volatile bool ended;

void left(WiFiEvent_t, WiFiEventInfo_t info) {
  int reason = info.wifi_sta_disconnected.reason;
  Serial.printf("left %d %s\n", reason, WiFi.disconnectReasonName((wifi_err_reason_t)reason));
  ended = true;
}

void address(WiFiEvent_t, WiFiEventInfo_t) {
  Serial.printf("ip %s\n", WiFi.localIP().toString().c_str());
  ended = true;
}

void attempt(const char *ssid, const char *password) {
  Serial.printf("begin %s\n", ssid);
  ended = false;
  WiFi.begin(ssid, password);
  while (!ended) {
    delay(10);
  }
  Serial.printf("status %d\n", WiFi.status());
}

void setup() {
  Serial.begin(115200);
  WiFi.onEvent(left, ARDUINO_EVENT_WIFI_STA_DISCONNECTED);
  WiFi.onEvent(address, ARDUINO_EVENT_WIFI_STA_GOT_IP);
  WiFi.mode(WIFI_STA);
  WiFi.setAutoReconnect(false);
  attempt("nowhere", "orbe-password");
  WiFi.disconnect();
  delay(100);
  attempt("orbe", "not-the-password");
  WiFi.disconnect();
  delay(100);
  WiFi.setAutoReconnect(true);
  attempt("orbe", "orbe-password");
}

void loop() {
  delay(1000);
}
