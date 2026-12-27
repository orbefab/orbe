#include <SPI.h>
#include <SD.h>

void setup() {
  Serial.begin(115200);
  if (!SD.begin(10)) {
    Serial.println("no card");
    return;
  }
  File in = SD.open("/hello.txt");
  while (in && in.available()) Serial.write(in.read());
  in.close();
  Serial.println();

  File log = SD.open("/log.csv", FILE_WRITE);
  for (int i = 0; i < 100; i++) log.printf("%d,%d\n", i, i * i % 97);
  log.close();
  File back = SD.open("/log.csv");
  Serial.printf("log %u bytes\n", (unsigned)back.size());
}

void loop() {}
