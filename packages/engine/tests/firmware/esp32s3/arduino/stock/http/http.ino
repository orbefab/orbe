// A stock HTTPClient sketch: joins a WPA2 access point, resolves hostnames over DNS, sends GET
// and POST requests over plain HTTP on one reused HTTPClient (keep-alive) and on separate
// connections (Connection: close), and prints the status codes and response bodies.
#include <HTTPClient.h>
#include <WiFi.h>

void setup() {
  Serial.begin(115200);
  Serial.println("ready");
  WiFi.mode(WIFI_STA);
  WiFi.begin("orbe", "orbe-password");
  while (WiFi.status() != WL_CONNECTED) {
    delay(50);
  }
  Serial.printf("ip %s\n", WiFi.localIP().toString().c_str());

  // Reused HTTPClient: GET, POST, and 404 over one keep-alive connection.
  {
    HTTPClient http;
    http.setReuse(true);

    http.begin("http://plain.orbe.test/config");
    int c1 = http.GET();
    String b1 = http.getString();
    http.end();
    Serial.printf("r1 %d %s\n", c1, b1.c_str());

    http.begin("http://plain.orbe.test/readings");
    http.addHeader("Content-Type", "application/json");
    int c2 = http.POST("{\"temp\":25.0}");
    String b2 = http.getString();
    http.end();
    Serial.printf("r2 %d %s\n", c2, b2.c_str());

    http.begin("http://plain.orbe.test/missing");
    int c3 = http.GET();
    String b3 = http.getString();
    http.end();
    Serial.printf("r3 %d %s\n", c3, b3.c_str());
  }

  // Separate connections with Connection: close, including a second hostname.
  {
    HTTPClient http2;
    http2.setReuse(false);
    http2.begin("http://plain.orbe.test/config");
    int c4 = http2.GET();
    String b4 = http2.getString();
    http2.end();
    Serial.printf("r4 %d %s\n", c4, b4.c_str());
  }

  {
    HTTPClient http3;
    http3.setReuse(false);
    http3.begin("http://other.orbe.test/echo");
    http3.addHeader("Content-Type", "text/plain");
    int c5 = http3.POST("hello-http");
    String b5 = http3.getString();
    http3.end();
    Serial.printf("r5 %d %s\n", c5, b5.c_str());
  }

  Serial.println("done");
}

void loop() {
  delay(1000);
}
