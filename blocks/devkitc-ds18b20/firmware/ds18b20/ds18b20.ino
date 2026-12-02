// Two DS18B20 sensors share one 1-Wire bus on GPIO4 with a 4.7k pull-up to 3V3. The sketch finds
// them by ROM search, prints each ROM once, then prints both temperatures every 3 seconds.
#include <OneWire.h>
#include <DallasTemperature.h>

const uint8_t ONE_WIRE_PIN = 4;

OneWire oneWire(ONE_WIRE_PIN);
DallasTemperature sensors(&oneWire);
DeviceAddress rom[2];
uint8_t found = 0;

void printRom(const DeviceAddress addr) {
  for (uint8_t i = 0; i < 8; i++) {
    if (addr[i] < 0x10) {
      Serial.print('0');
    }
    Serial.print(addr[i], HEX);
  }
}

void setup() {
  Serial.begin(115200);
  sensors.begin();
  // Wait out each conversion with delay() instead of polling the bus for the done bit. The
  // sensors are on VDD, so the bus is free either way, and the simulation runs faster without
  // thousands of read slots per conversion.
  sensors.setCheckForConversion(false);
  found = sensors.getDeviceCount();
  if (found > 2) {
    found = 2;
  }
  Serial.print("Found ");
  Serial.print(found);
  Serial.println(" sensors");
  for (uint8_t i = 0; i < found; i++) {
    sensors.getAddress(rom[i], i);
    Serial.print("Sensor ");
    Serial.print(i);
    Serial.print(" ROM ");
    printRom(rom[i]);
    Serial.println();
  }
}

void loop() {
  sensors.requestTemperatures();
  for (uint8_t i = 0; i < found; i++) {
    Serial.print("Sensor ");
    Serial.print(i);
    Serial.print(": ");
    Serial.print(sensors.getTempC(rom[i]), 2);
    Serial.println(" C");
  }
  // The 750 ms conversion and this delay make a 3 s loop.
  delay(2250);
}
