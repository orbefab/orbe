// A stock Wi-Fi station: it starts the radio, scans, joins the network "orbe" with or without a
// password, takes an address over DHCP and sets the clock over SNTP. From then on it answers each
// UDP packet to port 4210 with the packet's own bytes.
#include <WiFi.h>
#include <WiFiUdp.h>
#include <time.h>

WiFiUDP udp;

void setup() {
  Serial.begin(115200);
  Serial.println("ready");
  Serial.printf("mode %d\n", WiFi.mode(WIFI_STA));
  int found = WiFi.scanNetworks();
  Serial.printf("scan %d\n", found);
  bool open = false;
  for (int i = 0; i < found; i++) {
    Serial.printf("ap %s ch %d rssi %d auth %d\n", WiFi.SSID(i).c_str(), (int)WiFi.channel(i),
                  (int)WiFi.RSSI(i), (int)WiFi.encryptionType(i));
    open |= WiFi.SSID(i) == "orbe" && WiFi.encryptionType(i) == WIFI_AUTH_OPEN;
  }
  if (open) {
    WiFi.begin("orbe");
  } else {
    WiFi.begin("orbe", "orbe-password");
  }
  while (WiFi.status() != WL_CONNECTED) {
    delay(100);
  }
  Serial.printf("ip %s\n", WiFi.localIP().toString().c_str());
  configTime(0, 0, "pool.ntp.org");
  struct tm now;
  while (!getLocalTime(&now, 1000)) {
  }
  Serial.printf("time %04d-%02d-%02d\n", now.tm_year + 1900, now.tm_mon + 1, now.tm_mday);
  udp.begin(4210);
}

void loop() {
  int size = udp.parsePacket();
  if (size > 0) {
    char packet[64];
    int length = udp.read(packet, sizeof packet);
    Serial.printf("udp %.*s\n", length, packet);
    udp.beginPacket(udp.remoteIP(), udp.remotePort());
    udp.write((const uint8_t *)packet, length);
    udp.endPacket();
  }
  delay(10);
}
