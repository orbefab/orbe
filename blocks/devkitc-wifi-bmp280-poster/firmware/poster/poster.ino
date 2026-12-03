// Reads a GY-BMP280-3.3 over I2C, joins the WPA2 network "orbe-lab", reads its posting interval
// from http://plain.orbe.test/config, and POSTs each reading as JSON to
// https://api.orbe.test/readings over TLS, with the Orbe test CA pinned.
#include <WiFi.h>
#include <HTTPClient.h>
#include <NetworkClientSecure.h>
#include <Wire.h>
#include <Adafruit_BMP280.h>

// The Orbe test CA, a public test-only key: never trust it outside a simulation. On a bench,
// pin the CA that signed your own server's certificate instead.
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

Adafruit_BMP280 bmp;
unsigned long interval_ms = 10000;
unsigned long last = 0;
bool posted = false;

void readConfig() {
  HTTPClient http;
  http.begin("http://plain.orbe.test/config");
  int code = http.GET();
  if (code == 200) {
    String body = http.getString();
    int at = body.indexOf("\"interval_s\":");
    if (at >= 0) {
      long seconds = body.substring(at + 13).toInt();
      if (seconds > 0) {
        interval_ms = seconds * 1000UL;
      }
    }
  }
  Serial.printf("config %d, every %lu ms\n", code, interval_ms);
  http.end();
}

void post() {
  char body[64];
  snprintf(body, sizeof(body), "{\"temp\":%.2f,\"pressure\":%.2f}", bmp.readTemperature(),
           bmp.readPressure());
  NetworkClientSecure client;
  client.setCACert(ORBE_TEST_CA);
  HTTPClient http;
  http.begin(client, "https://api.orbe.test/readings");
  http.addHeader("Content-Type", "application/json");
  int code = http.POST(body);
  Serial.printf("POST %d %s\n", code, body);
  http.end();
}

void setup() {
  Serial.begin(115200);
  // The GY-BMP280-3.3 pulls SDO to ground, so the address is 0x76.
  if (!bmp.begin(BMP280_ADDRESS_ALT, BMP280_CHIPID)) {
    Serial.println("no BMP280");
    while (true) {
      delay(1000);
    }
  }
  WiFi.mode(WIFI_STA);
  WiFi.begin("orbe-lab", "breadboard");
  while (WiFi.status() != WL_CONNECTED) {
    delay(100);
  }
  Serial.printf("ip %s\n", WiFi.localIP().toString().c_str());
  readConfig();
}

void loop() {
  if (!posted || millis() - last >= interval_ms) {
    posted = true;
    last = millis();
    if (WiFi.status() == WL_CONNECTED) {
      post();
    }
  }
  delay(100);
}
