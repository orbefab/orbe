// Arduino-ESP32 maps ESP_LOGE to its own log_e, which the default core debug level compiles
// out. ESP_LOG_LEVEL is what ESP-IDF's ESP_LOGE expands to, the path ESP-IDF's own libraries
// log an error through.
void setup() {
  Serial.begin(115200);
  ESP_LOG_LEVEL(ESP_LOG_ERROR, "orbe", "one line 42");
  Serial.println("ready");
}

void loop() {
  delay(1000);
}
