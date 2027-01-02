#include <DHT.h>

const int DHT_PIN = 4;
const float ALARM_C = 28.0f;
const unsigned long READ_MS = 2200;
const unsigned long BLINK_MS = 250;

DHT dht(DHT_PIN, DHT11);

unsigned long lastRead = 0;
bool alarmOn = false;
bool ledState = false;

void setup() {
  Serial.begin(115200);
  pinMode(LED_BUILTIN, OUTPUT);
  digitalWrite(LED_BUILTIN, LOW);
  dht.begin();
  delay(2200);
  lastRead = millis() - READ_MS;
}

void loop() {
  unsigned long now = millis();
  if (now - lastRead >= READ_MS) {
    lastRead = now;
    float h = dht.readHumidity();
    float t = dht.readTemperature();
    if (!isnan(h) && !isnan(t)) {
      Serial.print("T=");
      Serial.print(t, 1);
      Serial.print(" C H=");
      Serial.print(h, 0);
      Serial.println(" %");
      alarmOn = t > ALARM_C;
      if (!alarmOn) {
        ledState = false;
        digitalWrite(LED_BUILTIN, LOW);
      }
    }
  }
  if (alarmOn) {
    ledState = !ledState;
    digitalWrite(LED_BUILTIN, ledState ? HIGH : LOW);
  }
  delay(BLINK_MS);
}
