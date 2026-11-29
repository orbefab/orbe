// A stock Arduino-ESP32 esp-mqtt sketch: joins a WPA2 access point, connects by hostname to an
// MQTT 3.1.1 broker on port 1883, subscribes to "cmd/#", receives an initial retained message and
// a live broker publish, publishes a QoS 1 reply on "state/relay", and stays alive across multiple
// PINGREQ/PINGRESP keepalive rounds.
#include <WiFi.h>
#include <mqtt_client.h>

static void on_mqtt_event(void *arg, esp_event_base_t base, int32_t event_id, void *event_data) {
  (void)arg;
  (void)base;
  esp_mqtt_event_handle_t event = (esp_mqtt_event_handle_t)event_data;
  switch ((esp_mqtt_event_id_t)event_id) {
    case MQTT_EVENT_CONNECTED: {
      Serial.printf("mqtt connected sp=%d\n", event->session_present);
      int sub_id = esp_mqtt_client_subscribe_single(event->client, "cmd/#", 1);
      Serial.printf("mqtt sub_sent id=%d\n", sub_id);
      break;
    }
    case MQTT_EVENT_SUBSCRIBED:
      Serial.printf("mqtt subscribed id=%d\n", event->msg_id);
      break;
    case MQTT_EVENT_DATA: {
      Serial.printf(
          "mqtt rx %.*s=%.*s retain=%d qos=%d\n",
          event->topic_len,
          event->topic,
          event->data_len,
          event->data,
          event->retain ? 1 : 0,
          event->qos);
      if (!event->retain && event->topic_len == 9 && memcmp(event->topic, "cmd/relay", 9) == 0) {
        char reply[32];
        int len = snprintf(reply, sizeof(reply), "ack:%.*s", event->data_len, event->data);
        if (len > 0) {
          int pub_id = esp_mqtt_client_publish(event->client, "state/relay", reply, len, 1, 0);
          Serial.printf("mqtt pub_sent id=%d\n", pub_id);
        }
      }
      break;
    }
    case MQTT_EVENT_PUBLISHED:
      Serial.printf("mqtt published id=%d\n", event->msg_id);
      break;
    case MQTT_EVENT_DISCONNECTED:
      Serial.println("mqtt disconnected");
      break;
    case MQTT_EVENT_ERROR:
      Serial.printf(
          "mqtt error type=%d\n",
          event->error_handle ? (int)event->error_handle->error_type : -1);
      break;
    default:
      break;
  }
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

  esp_mqtt_client_config_t cfg = {};
  cfg.broker.address.uri = "mqtt://mqtt.orbe.test";
  cfg.credentials.client_id = "esp32-mqtt";
  cfg.session.keepalive = 2;
  cfg.network.disable_auto_reconnect = true;

  esp_mqtt_client_handle_t client = esp_mqtt_client_init(&cfg);
  if (!client) {
    Serial.println("mqtt init failed");
    return;
  }
  esp_mqtt_client_register_event(client, MQTT_EVENT_ANY, on_mqtt_event, nullptr);
  esp_err_t err = esp_mqtt_client_start(client);
  Serial.printf("mqtt start %d\n", (int)err);
}

void loop() {
  delay(1000);
}
