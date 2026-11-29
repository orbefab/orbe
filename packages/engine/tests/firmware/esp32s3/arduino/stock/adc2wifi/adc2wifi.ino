// A stock Wi-Fi station that reads an ADC1 pin (GPIO6) and an ADC2 pin (GPIO12) before
// connecting, after connecting (while idle/dozing), and while transmitting UDP frames.
#include <WiFi.h>
#include <WiFiUdp.h>

void setup() {
  Serial.begin(115200);
  Serial.println("ready");
  Serial.printf(
    "off adc1 %u %lu adc2 %u %lu\n",
    analogRead(6),
    (unsigned long)analogReadMilliVolts(6),
    analogRead(12),
    (unsigned long)analogReadMilliVolts(12)
  );

  WiFi.mode(WIFI_STA);
  WiFi.begin("orbe", "orbe-password");
  while (WiFi.status() != WL_CONNECTED) {
    delay(50);
  }
  Serial.printf("ip %s\n", WiFi.localIP().toString().c_str());

  delay(200);
  Serial.printf(
    "on adc1 %u %lu adc2 %u %lu\n",
    analogRead(6),
    (unsigned long)analogReadMilliVolts(6),
    analogRead(12),
    (unsigned long)analogReadMilliVolts(12)
  );

  WiFiUDP udp;
  udp.begin(12345);
  uint8_t payload[512];
  memset(payload, 0x55, sizeof(payload));
  int ok = 0;
  int busy = 0;
  for (int p = 0; p < 6; p++) {
    udp.beginPacket(WiFi.gatewayIP(), 12345);
    udp.write(payload, sizeof(payload));
    udp.endPacket();
    for (int i = 0; i < 400; i++) {
      uint16_t raw = analogRead(12);
      if (raw == 65535) {
        busy++;
      } else {
        ok++;
      }
    }
  }
  Serial.printf("tx ok %d busy %d adc1 %u\n", ok, busy, analogRead(6));
}

void loop() {
  delay(1000);
}
