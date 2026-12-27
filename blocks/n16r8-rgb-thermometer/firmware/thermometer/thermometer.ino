// A room thermometer you read by its colour. A DS18B20 on GPIO4 measures the room every 2 seconds,
// and the board's own RGB LED on GPIO48 shows it: blue when cold, green when pleasant, orange when
// warm and red when hot. The LED turns purple when no sensor answers.
#include <OneWire.h>
#include <DallasTemperature.h>

const uint8_t SENSOR_PIN = 4;
const uint8_t LED_PIN = 48;

const float PLEASANT = 18.0;  // green from here
const float WARM = 25.0;      // orange from here
const float HOT = 30.0;       // red from here

OneWire oneWire(SENSOR_PIN);
DallasTemperature sensors(&oneWire);

void show(const char *name, uint8_t red, uint8_t green, uint8_t blue) {
  rgbLedWrite(LED_PIN, red, green, blue);
  Serial.println(name);
}

void setup() {
  Serial.begin(115200);
  sensors.begin();
  // The sensor needs 750 ms for a reading. Wait that long instead of asking it over and over.
  sensors.setCheckForConversion(false);
}

void loop() {
  sensors.requestTemperatures();
  float celsius = sensors.getTempCByIndex(0);
  if (celsius == DEVICE_DISCONNECTED_C) {
    show("no sensor", 24, 0, 24);
  } else {
    Serial.printf("%.1f C ", celsius);
    if (celsius < PLEASANT) {
      show("cold", 0, 0, 40);
    } else if (celsius < WARM) {
      show("pleasant", 0, 32, 0);
    } else if (celsius < HOT) {
      show("warm", 40, 14, 0);
    } else {
      show("hot", 40, 0, 0);
    }
  }
  delay(1250);
}
