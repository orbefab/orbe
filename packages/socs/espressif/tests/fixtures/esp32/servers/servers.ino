// A stock station that talks to servers on a WPA2 network: HTTP and HTTPS requests with
// HTTPClient, HTTPS with the scene's certificate authority, with no check, with an authority that
// did not sign the certificate and to a name the certificate does not hold, and MQTT with the
// core's esp-mqtt client. Each line it prints is one answer. It restarts once first.
#include <HTTPClient.h>
#include <NetworkClientSecure.h>
#include <WiFi.h>
#include <mqtt_client.h>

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

static void request(NetworkClient &client, const char *tag, const char *url, const char *post) {
  HTTPClient http;
  http.begin(client, url);
  int code = post ? http.POST(String(post)) : http.GET();
  String body = code > 0 ? http.getString() : String();
  Serial.printf("%s %d %s\n", tag, code, body.c_str());
  http.end();
}

static void https(const char *tag, const char *ca, const char *url, const char *post = nullptr) {
  NetworkClientSecure client;
  if (ca) {
    client.setCACert(ca);
  } else {
    client.setInsecure();
  }
  request(client, tag, url, post);
  char why[80] = "";
  int error = client.lastError(why, sizeof(why));
  if (error < 0) {
    Serial.printf("%s error %d %s\n", tag, error, why);
  }
}

static void on_mqtt(void *, esp_event_base_t, int32_t id, void *data) {
  auto event = static_cast<esp_mqtt_event_handle_t>(data);
  if (id == MQTT_EVENT_CONNECTED) {
    esp_mqtt_client_subscribe_single(event->client, "cmd/#", 1);
  } else if (id == MQTT_EVENT_DATA) {
    Serial.printf("mqtt %.*s=%.*s retain %d\n", event->topic_len, event->topic, event->data_len, event->data, event->retain);
    if (!event->retain) {
      esp_mqtt_client_publish(event->client, "state/relay", event->data, event->data_len, 1, 0);
    }
  } else if (id == MQTT_EVENT_PUBLISHED) {
    Serial.println("mqtt published");
  } else if (id == MQTT_EVENT_ERROR) {
    Serial.println("mqtt error");
  }
}

void setup() {
  if (esp_reset_reason() == ESP_RST_POWERON) {
    ESP.restart();
  }
  Serial.begin(115200);
  Serial.println("ready");
  WiFi.mode(WIFI_STA);
  WiFi.begin("orbe", "orbe-password");
  while (WiFi.status() != WL_CONNECTED) {
    delay(50);
  }
  Serial.printf("ip %s\n", WiFi.localIP().toString().c_str());

  NetworkClient plain;
  request(plain, "get", "http://plain.orbe.test/config", nullptr);
  request(plain, "post", "http://plain.orbe.test/readings", "{\"temp\":25.0}");
  request(plain, "missing", "http://plain.orbe.test/missing", nullptr);

  esp_mqtt_client_config_t config = {};
  config.broker.address.uri = "mqtt://mqtt.orbe.test";
  esp_mqtt_client_handle_t mqtt = esp_mqtt_client_init(&config);
  esp_mqtt_client_register_event(mqtt, MQTT_EVENT_ANY, on_mqtt, nullptr);
  esp_mqtt_client_start(mqtt);
  delay(500);

  https("tls post", ORBE_TEST_CA, "https://api.orbe.test/readings", "{\"temp\":25.0}");
  https("tls get", ORBE_TEST_CA, "https://api.orbe.test/config");
  https("tls unchecked", nullptr, "https://api.orbe.test/config");
  https("tls wrong ca", WRONG_CA, "https://api.orbe.test/config");
  https("tls wrong name", ORBE_TEST_CA, "https://plain.orbe.test/config");
  Serial.println("done");
}

void loop() {
  delay(1000);
}
