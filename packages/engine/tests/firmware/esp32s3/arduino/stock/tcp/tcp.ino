// A stock WiFiClient sketch: joins a WPA2 access point, connects to an open TCP port, exchanges
// multi-segment data both ways, closes with FIN, and checks immediate refusal on a closed port.
#include <WiFi.h>

static const size_t PAYLOAD_LEN = 3600;
static uint8_t tx_buf[PAYLOAD_LEN];
static uint8_t rx_buf[PAYLOAD_LEN];

void setup() {
  Serial.begin(115200);
  Serial.println("ready");
  WiFi.mode(WIFI_STA);
  WiFi.begin("orbe", "orbe-password");
  while (WiFi.status() != WL_CONNECTED) {
    delay(50);
  }
  Serial.printf("ip %s\n", WiFi.localIP().toString().c_str());

  for (size_t i = 0; i < PAYLOAD_LEN; i++) {
    tx_buf[i] = (uint8_t)((i * 31 + 17) & 0xff);
  }

  IPAddress server(192, 168, 1, 1);
  WiFiClient client;
  int opened = client.connect(server, 7000);
  Serial.printf("open %d\n", opened);
  if (opened) {
    size_t sent = 0;
    while (sent < PAYLOAD_LEN) {
      size_t n = client.write(tx_buf + sent, PAYLOAD_LEN - sent);
      if (n == 0) {
        break;
      }
      sent += n;
    }
    Serial.printf("sent %u\n", (unsigned)sent);

    size_t got = 0;
    unsigned long deadline = millis() + 3000;
    while (got < PAYLOAD_LEN && millis() < deadline) {
      int avail = client.available();
      if (avail > 0) {
        int n = client.read(rx_buf + got, PAYLOAD_LEN - got);
        if (n > 0) {
          got += (size_t)n;
        }
      } else if (!client.connected()) {
        break;
      } else {
        delay(2);
      }
    }
    size_t bad = 0;
    for (size_t i = 0; i < got; i++) {
      if (rx_buf[i] != (uint8_t)(tx_buf[i] ^ 0x5a)) {
        bad++;
      }
    }
    Serial.printf("recv %u bad %u\n", (unsigned)got, (unsigned)bad);
    client.stop();
    Serial.println("closed 1");
  }

  unsigned long t0 = millis();
  WiFiClient refused;
  int opened_closed = refused.connect(server, 7001);
  unsigned long dt = millis() - t0;
  Serial.printf("refused %d ms %lu\n", opened_closed, dt);
}

void loop() {
  delay(1000);
}
