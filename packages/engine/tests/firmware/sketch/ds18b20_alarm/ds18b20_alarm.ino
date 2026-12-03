#include <OneWire.h>
#include <DallasTemperature.h>

static const uint8_t PIN_DQ = 2;
static OneWire oneWire(PIN_DQ);
static DallasTemperature sensors(&oneWire);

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
  sensors.setAutoSaveScratchPad(false);
  sensors.setCheckForConversion(false);
  uint8_t count = sensors.getDeviceCount();
  Serial.print(F("n="));
  Serial.println(count);
  if (count < 2) {
    return;
  }
  DeviceAddress a0, a1;
  sensors.getAddress(a0, 0);
  sensors.getAddress(a1, 1);
  sensors.setResolution(a0, 9);
  sensors.setResolution(a1, 9);
  // Sensor 0 alarms at >= 25 C or <= 10 C; sensor 1 alarms at >= 40 C or <= 10 C.
  sensors.setHighAlarmTemp(a0, 25);
  sensors.setLowAlarmTemp(a0, 10);
  sensors.setHighAlarmTemp(a1, 40);
  sensors.setLowAlarmTemp(a1, 10);

  sensors.requestTemperatures();

  // Read raw scratchpad of sensor 0 to verify 9-bit undefined low 3 bits are zeroed.
  uint8_t sp[9];
  sensors.readScratchPad(a0, sp);
  uint16_t raw0 = (uint16_t)sp[0] | ((uint16_t)sp[1] << 8);
  Serial.print(F("raw0="));
  printHexByte((uint8_t)(raw0 >> 8));
  printHexByte((uint8_t)(raw0 & 0xFF));
  Serial.print(F(" cfg0="));
  printHexByte(sp[4]);
  Serial.println();

  Serial.print(F("t0="));
  Serial.println(sensors.getTempC(a0), 4);
  Serial.print(F("t1="));
  Serial.println(sensors.getTempC(a1), 4);

  sensors.resetAlarmSearch();
  DeviceAddress flagged;
  uint8_t alarms = 0;
  while (sensors.alarmSearch(flagged)) {
    alarms++;
    Serial.print(F("alarm="));
    printAddr(flagged);
    Serial.println();
  }
  Serial.print(F("alarms="));
  Serial.println(alarms);
}

void loop() {
  delay(250);
}
