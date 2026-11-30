// A stock WiFiClientSecure and HTTPClient sketch: joins a WPA2 access point and makes HTTPS
// requests with the Orbe test CA pinned by setCACert, two on one reused connection, then one with
// setInsecure, one with a CA that did not sign the server's certificate, one to a host name the
// certificate does not name, one to the router's address, and a plain HTTP request to a host
// that serves HTTPS only. It prints each status code, body and the client's last TLS error, and
// the cycles the first request took, handshake included.
#include <HTTPClient.h>
#include <NetworkClientSecure.h>
#include <WiFi.h>

// The Orbe test CA, a public test-only key: never trust it outside a simulation.
static const char ORBE_TEST_CA[] =
  "-----BEGIN CERTIFICATE-----\n"
  "MIIDGDCCAgCgAwIBAgIQSC1XDN6ZFIIKDEqP8hNu4TANBgkqhkiG9w0BAQsFADAm\n"
  "MSQwIgYDVQQDDBtPcmJlIFRlc3QgQ0EgKERPIE5PVCBUUlVTVCkwHhcNMjAwMTAx\n"
  "MDAwMDAwWhcNNDkxMjMxMjM1OTU5WjAmMSQwIgYDVQQDDBtPcmJlIFRlc3QgQ0Eg\n"
  "KERPIE5PVCBUUlVTVCkwggEiMA0GCSqGSIb3DQEBAQUAA4IBDwAwggEKAoIBAQD4\n"
  "FuCnfUxS2euCR1GT+nm8NPflUmtMD59n/9nyXkykMeotth87c0D2soMr+Ji5ZLW+\n"
  "JrwKr+MauA29gdsiuCJo0U9AcBMA22icx8LGQucwQJkkF+xQN63wzkwqCBidNZ3E\n"
  "x+dnYxlipw6gm/nLkp7QqtkkEFB7Gcb5l7ZlrzQ0YjzavaYR7Wu70gYQrscgcRWe\n"
  "KsJjv+Y6CJTS4WScuFJCh0vF6C4ptI6h1/TiZC2OdjD5TV9ZyDCmYGlW8gM40bQX\n"
  "FAfOohXpMtAzUxHkslVXyVk1iU83ZzlGc5ygFKSPiR/o2mMuXO6WeE+6DiSHClgG\n"
  "jI28yaQtOYaE73KHJyWFAgMBAAGjQjBAMA8GA1UdEwEB/wQFMAMBAf8wDgYDVR0P\n"
  "AQH/BAQDAgEGMB0GA1UdDgQWBBSy78Rh/jyzXCaO9VXkPJUv8HE2LzANBgkqhkiG\n"
  "9w0BAQsFAAOCAQEAPXYKBnFEM2hxIUw9M216wTyJuYvM9u/mbDcLvh4yrUfWLeJ9\n"
  "IHpI3vlufRTJWt4O+eGr+jnnIAFO20nVZlm68yK3vOOOOVh9Oo4npuWAKWLnWgg4\n"
  "ufhniT8CYDMMN1UdR5UmWaHzaBj3XQT3wNB04lL6K21Hi8ZdG6VtrLtpjNrFKHtD\n"
  "yRFWKBBlIAwxxiVF8dAYzSp4wm/DLqRtWtNLl2GoKX48W2uTxmvTXk9pPRyAgORn\n"
  "X7joemijqQCrntPt4q3hglYFqCQKC5fbQ7PYd9G61n46ucje4sMOlUoZyk1i4l6t\n"
  "uNTOp7z24/VIpgFyugY0+uOP+ct9I7E1eVPY4w==\n"
  "-----END CERTIFICATE-----\n";

// A certificate that signed nothing the server sends.
static const char WRONG_CA[] =
  "-----BEGIN CERTIFICATE-----\n"
  "MIIDITCCAgmgAwIBAgIQIwzLgemAtpP8JL+R8TpByTANBgkqhkiG9w0BAQsFADAm\n"
  "MSQwIgYDVQQDDBtPcmJlIFRlc3QgQ0EgKERPIE5PVCBUUlVTVCkwHhcNMjAwMTAx\n"
  "MDAwMDAwWhcNNDkxMjMxMjM1OTU5WjAdMRswGQYDVQQDDBJ3cm9uZy1jYS5vcmJl\n"
  "LnRlc3QwggEiMA0GCSqGSIb3DQEBAQUAA4IBDwAwggEKAoIBAQDx7yyB1it1T/ZK\n"
  "mvQC4VHtsS6q5/5PW7t+O/DD3ZXjnpilRcMkvMlFWZcSdcT0d7GOy8ZBf+HkYG2N\n"
  "4MPnC9OjMdZD/9yKrIJERFimayt216xRsoqB6x7RBFswIuW1worwb8RL6cMoR9yd\n"
  "mhZJiA86LjGj5RvTa3KOpn7dg0delzGea4h2q9jUHuCJ/vVDPJDhxTzCrcnfD92O\n"
  "bUy0McI5z7+RaOvB3wnT3/zwMujHDZFoZmTIHuS0sFMfUpUlpfcojlkjVKExqNMp\n"
  "YtFrfL02kenOCWUILkNl6lMjeeXYuxTsik0zeEJnSBz6KKljFybVDYDMxr310oGN\n"
  "uC8cymVxAgMBAAGjVDBSMAwGA1UdEwEB/wQCMAAwDgYDVR0PAQH/BAQDAgWgMBMG\n"
  "A1UdJQQMMAoGCCsGAQUFBwMBMB0GA1UdEQQWMBSCEndyb25nLWNhLm9yYmUudGVz\n"
  "dDANBgkqhkiG9w0BAQsFAAOCAQEAe3DD3CZLAt/+pI/nuMshRSCEeS20T7uGmRAl\n"
  "4SOS6V1yQ7kFV1k/wjYo6mpp/8nYJejUvwwM/XMsYCU8/h+gsKXDbY2a9Q3Gi32S\n"
  "fQ9CboZWp/V1fw10gqeXRylMXebyeq+oPrDEeBNz1n8gnaNjLvkxJBr5qjiQ1IwQ\n"
  "ULgMu0p6KOe24HjhuYunjrVz2fezTbhQPWUwcekFme4fbMrKkg6c1TgkeDFHI9+X\n"
  "+eX+Xpt75Y0cZKf8RMvIqL++lKvwgyvsWnLjbxkqblthbIWcfYreUoqg3sjvGqhH\n"
  "kTqBktcW4PP14rG6cd1wV9v1gbubSPiknro1R0VChild4beBWg==\n"
  "-----END CERTIFICATE-----\n"
  ".\n";

static void report(const char *tag, int code, HTTPClient &http, NetworkClientSecure *client) {
  String body = code > 0 ? http.getString() : String("");
  char err[96] = "";
  int last = client ? client->lastError(err, sizeof(err)) : 0;
  Serial.printf("%s %d %s err %d\n", tag, code, body.c_str(), last);
}

void setup() {
  Serial.begin(115200);
  Serial.println("ready");
  WiFi.mode(WIFI_STA);
  WiFi.begin("orbe", "orbe-password");
  while (WiFi.status() != WL_CONNECTED) {
    delay(50);
  }
  Serial.printf("ip %s\n", WiFi.localIP().toString().c_str());

  // The test CA, and two requests on one connection.
  {
    NetworkClientSecure client;
    client.setCACert(ORBE_TEST_CA);
    HTTPClient http;
    http.setReuse(true);
    uint32_t start = ESP.getCycleCount();
    http.begin(client, "https://api.orbe.test/readings");
    http.addHeader("Content-Type", "application/json");
    int code = http.POST("{\"temp\":25.0}");
    uint32_t cycles = ESP.getCycleCount() - start;
    report("s1", code, http, &client);
    Serial.printf("s1 cycles %u\n", (unsigned)cycles);
    http.end();
    http.begin(client, "https://api.orbe.test/config");
    report("s2", http.GET(), http, &client);
    http.end();
  }

  // setInsecure: no chain or name check.
  {
    NetworkClientSecure client;
    client.setInsecure();
    HTTPClient http;
    http.setReuse(false);
    http.begin(client, "https://api.orbe.test/config");
    report("s3", http.GET(), http, &client);
    http.end();
  }

  // A CA that did not sign the server's certificate.
  {
    NetworkClientSecure client;
    client.setCACert(WRONG_CA);
    HTTPClient http;
    http.begin(client, "https://api.orbe.test/config");
    report("s4", http.GET(), http, &client);
    http.end();
  }

  // A host name the server's certificate does not name.
  {
    NetworkClientSecure client;
    client.setCACert(ORBE_TEST_CA);
    HTTPClient http;
    http.begin(client, "https://plain.orbe.test/config");
    report("s5", http.GET(), http, &client);
    http.end();
  }

  // The router's address, with no checks.
  {
    NetworkClientSecure client;
    client.setInsecure();
    HTTPClient http;
    http.setReuse(false);
    http.begin(client, "https://192.168.1.1/config");
    report("s6", http.GET(), http, &client);
    http.end();
  }

  // Plain HTTP to the host that serves HTTPS only.
  {
    HTTPClient http;
    http.begin("http://api.orbe.test/config");
    report("s7", http.GET(), http, nullptr);
    http.end();
  }

  Serial.println("done");
}

void loop() {
  delay(1000);
}
