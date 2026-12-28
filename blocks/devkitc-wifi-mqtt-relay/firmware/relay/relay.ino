// Joins the WPA2 network "orbe-lab" and connects to the MQTT broker mqtt.orbe.test with
// ESP-IDF's esp-mqtt client, which the Arduino-ESP32 core carries. It subscribes to
// "cmd/relay": "on" drives GPIO4 high, which closes a 5 V relay module's contact, and "off"
// drives it low. It publishes the relay's state on "state/relay" after each command and each
// time it connects. Send commands retained: the broker then repeats the last one after a dropped
// connection or a restart, so the relay ends up where you last put it.
#include <WiFi.h>
#include <mqtt_client.h>

const char *ssid = "orbe-lab";
const char *password = "breadboard";
const char *broker = "mqtt://mqtt.orbe.test";

const int relayPin = 4;
bool relayOn = false;

void setRelay(esp_mqtt_client_handle_t client, bool on) {
  relayOn = on;
  digitalWrite(relayPin, on ? HIGH : LOW);
  const char *state = on ? "on" : "off";
  esp_mqtt_client_publish(client, "state/relay", state, 0, 1, 0);
  Serial.printf("relay %s\n", state);
}

void onMqtt(void *arg, esp_event_base_t base, int32_t id, void *data) {
  esp_mqtt_event_handle_t event = (esp_mqtt_event_handle_t)data;
  switch ((esp_mqtt_event_id_t)id) {
    case MQTT_EVENT_CONNECTED:
      Serial.println("mqtt connected");
      esp_mqtt_client_subscribe_single(event->client, "cmd/relay", 1);
      setRelay(event->client, relayOn);  // report the state, and leave the relay as it is
      break;
    case MQTT_EVENT_DATA:
      if (event->data_len == 2 && memcmp(event->data, "on", 2) == 0) {
        setRelay(event->client, true);
      } else if (event->data_len == 3 && memcmp(event->data, "off", 3) == 0) {
        setRelay(event->client, false);
      }
      break;
    case MQTT_EVENT_DISCONNECTED:
      Serial.println("mqtt disconnected");
      break;
    default:
      break;
  }
}

void setup() {
  Serial.begin(115200);
  pinMode(relayPin, OUTPUT);
  digitalWrite(relayPin, LOW);
  WiFi.mode(WIFI_STA);
  WiFi.begin(ssid, password);
  unsigned long start = millis();
  while (WiFi.status() != WL_CONNECTED) {  // it keeps trying until the network answers
    delay(100);
    if (millis() - start > 10000) {
      Serial.println("no Wi-Fi, check the name and password");
      start = millis();
    }
  }
  Serial.printf("ip %s\n", WiFi.localIP().toString().c_str());

  esp_mqtt_client_config_t config = {};
  config.broker.address.uri = broker;
  config.credentials.client_id = "devkitc-relay";
  esp_mqtt_client_handle_t client = esp_mqtt_client_init(&config);
  esp_mqtt_client_register_event(client, MQTT_EVENT_ANY, onMqtt, nullptr);
  esp_mqtt_client_start(client);
}

void loop() {
  delay(1000);
}
