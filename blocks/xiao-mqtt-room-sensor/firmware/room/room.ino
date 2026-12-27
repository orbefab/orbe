// Reports a room to an MQTT broker. A BME280 on D4 (SDA) and D5 (SCL) gives the temperature,
// the humidity and the air pressure, and each goes to its own topic every 5 seconds. The broker
// keeps the last value, so a dashboard that connects later has it at once.
#include <Adafruit_BME280.h>
#include <PubSubClient.h>
#include <WiFi.h>
#include <Wire.h>

const char *WIFI_NAME = "orbe-lab";
const char *WIFI_PASSWORD = "breadboard";
const char *BROKER = "mqtt.orbe.test";
const unsigned long EVERY_MS = 5000;

WiFiClient network;
PubSubClient mqtt(network);
Adafruit_BME280 sensor;
bool sensorFound = false;

void connect() {
  if (WiFi.status() != WL_CONNECTED) {
    Serial.println("waiting for Wi-Fi");
    while (WiFi.status() != WL_CONNECTED) {
      delay(100);  // the ESP32 joins again by itself
    }
  }
  while (!mqtt.connected()) {
    if (mqtt.connect("xiao-room-sensor")) {
      Serial.println("connected to the broker");
    } else {
      Serial.printf("no broker, state %d\n", mqtt.state());
      delay(2000);
      return;  // look at the Wi-Fi again first
    }
  }
}

void report(const char *topic, float value) {
  char text[12];
  snprintf(text, sizeof text, "%.1f", value);
  mqtt.publish(topic, text, true);  // true asks the broker to keep it
  Serial.printf("%s %s\n", topic, text);
}

void setup() {
  Serial.begin(115200);
  pinMode(LED_BUILTIN, OUTPUT);
  digitalWrite(LED_BUILTIN, HIGH);  // this board's LED lights while its pin is low
  sensorFound = sensor.begin(0x76);
  if (!sensorFound) {
    Serial.println("no BME280 at 0x76, check SDA on D4 and SCL on D5");
  }
  WiFi.mode(WIFI_STA);
  WiFi.begin(WIFI_NAME, WIFI_PASSWORD);
  mqtt.setServer(BROKER, 1883);
}

void loop() {
  static unsigned long last = 0;
  static bool first = true;
  if (WiFi.status() != WL_CONNECTED || !mqtt.connected()) {
    connect();
    return;
  }
  mqtt.loop();
  if (sensorFound && (first || millis() - last >= EVERY_MS)) {
    first = false;
    last = millis();
    digitalWrite(LED_BUILTIN, LOW);
    report("room/temperature", sensor.readTemperature());
    report("room/humidity", sensor.readHumidity());
    report("room/pressure", sensor.readPressure() / 100.0F);
    delay(50);  // long enough to see the LED blink
    digitalWrite(LED_BUILTIN, HIGH);
  }
  delay(10);
}
