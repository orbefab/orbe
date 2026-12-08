// A stock Wi-Fi station that gives itself a MAC before it joins. It starts the radio, sets the
// station's MAC to 02:6f:72:62:65:42 with esp_wifi_set_mac, joins a WPA2 access point and takes
// an address over DHCP.
#include <WiFi.h>
#include <esp_wifi.h>

void setup() {
  Serial.begin(115200);
  WiFi.mode(WIFI_STA);
  uint8_t mac[6] = {0x02, 0x6f, 0x72, 0x62, 0x65, 0x42};
  Serial.printf("set_mac %d\n", (int)esp_wifi_set_mac(WIFI_IF_STA, mac));
  WiFi.begin("orbe", "orbe-password");
  while (WiFi.status() != WL_CONNECTED) {
    delay(100);
  }
  Serial.printf("ip %s\n", WiFi.localIP().toString().c_str());
}

void loop() {
  delay(1000);
}
