#include <SPI.h>
#include <SD.h>

const int sensorPin = A0;
const int cardCs = 10;
// On USB, the Nano's 5V rail (AVCC) sits near 4.76 V after its Schottky diode.
const float vRef = 4.76f;

bool logging = false;
unsigned long lastSecond = 0;

float readTemperature() {
  float voltage = analogRead(sensorPin) / 1024.0f * vRef;
  return (voltage - 0.5f) * 100.0f;
}

// Opens and closes the file for each line, so a card pulled out later keeps every line before.
bool save(unsigned long second, float celsius) {
  File log = SD.open("log.csv", FILE_WRITE);
  if (!log) return false;
  bool saved = log.size() > 0 || log.println(F("second,celsius")) > 0;
  log.print(second);
  log.print(',');
  saved = log.println(celsius, 1) > 0 && saved;
  log.close();
  return saved;
}

void setup() {
  Serial.begin(115200);
}

void loop() {
  unsigned long second = millis() / 1000;
  if (second == lastSecond) return;
  lastSecond = second;

  if (!logging) {
    SD.end();
    logging = SD.begin(cardCs);
    Serial.println(logging ? F("card ready") : F("no card"));
  }
  if (logging) {
    float celsius = readTemperature();
    logging = save(second, celsius);
    Serial.print(logging ? F("saved ") : F("not saved "));
    Serial.print(second);
    Serial.print(',');
    Serial.println(celsius, 1);
  }
}
