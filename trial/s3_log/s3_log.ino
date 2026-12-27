#include <SPI.h>
#include <SD.h>
void setup() {
  Serial.begin(115200);
  if (!SD.begin(10)) { Serial.println("no card"); return; }
  File in = SD.open("/hello.txt");
  Serial.print("read: ");
  while (in.available()) Serial.write(in.read());
  in.close();
  Serial.println();
  File log = SD.open("/log.csv", FILE_WRITE);
  for (int i = 0; i < 100; i++) { log.print(i); log.print(','); log.println(i * i % 97); }
  log.close();
  File back = SD.open("/log.csv");
  unsigned long n = 0, sum = 0;
  while (back.available()) { sum = sum * 31 + back.read(); n++; }
  back.close();
  Serial.print("log "); Serial.print(n); Serial.print(" bytes, sum "); Serial.println(sum, HEX);
  Serial.print("done at "); Serial.println(millis());
}
void loop() {}
