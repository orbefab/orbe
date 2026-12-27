#include <SPI.h>
#include <SdFat.h>
SdFat sd;
void setup() {
  Serial.begin(115200);
  if (!sd.begin(10, SD_SCK_MHZ(8))) { Serial.print("no card "); Serial.println(sd.sdErrorCode()); return; }
  Serial.print("type "); Serial.print(sd.card()->type()); Serial.print(" sectors "); Serial.println(sd.card()->sectorCount());
  File32 log = sd.open("log.csv", O_WRONLY | O_CREAT | O_APPEND);
  for (int i = 0; i < 100; i++) { log.print(i); log.print(','); log.println(i * i % 97); }
  log.close();
  File32 back = sd.open("log.csv", O_RDONLY);
  unsigned long n = 0, sum = 0;
  while (back.available()) { sum = sum * 31 + back.read(); n++; }
  Serial.print("log "); Serial.print(n); Serial.print(" bytes, sum "); Serial.println(sum, HEX);
  Serial.print("done at "); Serial.println(millis());
}
void loop() {}
