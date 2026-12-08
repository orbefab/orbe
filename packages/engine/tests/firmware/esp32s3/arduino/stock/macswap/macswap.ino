// A stock Wi-Fi station that changes its MAC after it joins. It joins a WPA2 access point on
// the MAC its eFuses hold and takes an address over DHCP. Then it leaves, sets the station's
// MAC to da:aa:f5:ed:7f:a0 with esp_wifi_set_mac, joins again and takes another address. A
// scene gives that MAC to the ESP32-S3 at a.mod.u1, the chip of a DevKitC-1 named `a`.
#include <WiFi.h>
#include <esp_wifi.h>

static void join() {
  WiFi.begin("orbe", "orbe-password");
  while (WiFi.status() != WL_CONNECTED) {
    delay(100);
  }
  Serial.printf("ip %s\n", WiFi.localIP().toString().c_str());
}

void setup() {
  Serial.begin(115200);
  WiFi.mode(WIFI_STA);
  join();
  WiFi.disconnect();
  while (WiFi.status() == WL_CONNECTED) {
    delay(100);
  }
  uint8_t mac[6] = {0xda, 0xaa, 0xf5, 0xed, 0x7f, 0xa0};
  Serial.printf("set_mac %d\n", (int)esp_wifi_set_mac(WIFI_IF_STA, mac));
  join();
}

void loop() {
  delay(1000);
}
