#include <OneWire.h>
#include <DallasTemperature.h>

static const uint8_t PIN_DQ = 2;
static OneWire oneWire(PIN_DQ);
static DallasTemperature sensors(&oneWire);
static DeviceAddress addrs[4];
static uint8_t count = 0;

static void printHexByte(uint8_t b) {
  if (b < 0x10) {
    Serial.print('0');
  }
  Serial.print(b, HEX);
}

static void printAddr(const DeviceAddress addr) {
  for (uint8_t i = 0; i < 8; i++) {
    printHexByte(addr[i]);
  }
}

void setup() {
  Serial.begin(115200);
  sensors.begin();
  count = sensors.getDeviceCount();
  if (count > 4) {
    count = 4;
  }
  Serial.print(F("n="));
  Serial.print(count);
  Serial.print(F(" p="));
  Serial.println(sensors.isParasitePowerMode() ? 1 : 0);
  for (uint8_t i = 0; i < count; i++) {
    sensors.getAddress(addrs[i], i);
    Serial.print(F("r"));
    Serial.print(i);
    Serial.print('=');
    printAddr(addrs[i]);
    Serial.println();
  }
}

void loop() {
  if (count == 0) {
    delay(250);
    return;
  }
  sensors.requestTemperatures();
  for (uint8_t i = 0; i < count; i++) {
    float c = sensors.getTempC(addrs[i]);
    Serial.print(F("t"));
    Serial.print(i);
    Serial.print('=');
    Serial.println(c, 4);
  }
  delay(250);
}
