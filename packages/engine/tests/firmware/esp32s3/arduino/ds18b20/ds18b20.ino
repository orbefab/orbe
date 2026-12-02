#include <OneWire.h>
#include <DallasTemperature.h>

static const uint8_t PIN_DQ = 4;
static OneWire oneWire(PIN_DQ);
static DallasTemperature sensors(&oneWire);
static bool done = false;

void setup() {
  Serial.begin(115200);
  sensors.begin();
  sensors.setAutoSaveScratchPad(false);
  sensors.setCheckForConversion(false);
  uint8_t count = sensors.getDeviceCount();
  Serial.printf("n=%u p=%u\n", count, sensors.isParasitePowerMode() ? 1 : 0);
  if (count > 0) {
    sensors.setResolution(9);
    sensors.requestTemperatures();
    float c = sensors.getTempCByIndex(0);
    Serial.printf("t0=%.4f\n", c);
  }
  Serial.printf("DS18B20 DONE\n");
  done = true;
}

void loop() {
  if (done) {
    delay(100);
  }
}
