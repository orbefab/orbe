// A 240x240 ST7789 and an SD card share SPI. Draws, logs, draws again.
#include <SPI.h>
#include <SD.h>
const int CARD = 10, TFT = 9, DC = 8, RST = 7;
void send(bool data, const uint8_t *p, int n) {
  SPI.beginTransaction(SPISettings(8000000, MSBFIRST, SPI_MODE0));
  digitalWrite(DC, data); digitalWrite(TFT, LOW);
  while (n--) SPI.transfer(*p++);
  digitalWrite(TFT, HIGH); SPI.endTransaction();
}
void command(uint8_t c) { send(false, &c, 1); }
void data(uint8_t a, uint8_t b, uint8_t c, uint8_t d, int n) { uint8_t v[] = {a, b, c, d}; send(true, v, n); }
void bar(int y, uint8_t hi, uint8_t lo) {
  command(0x2A); data(0, 0, 0, 239, 4);
  command(0x2B); data(0, y, 0, y + 19, 4);
  command(0x2C);
  SPI.beginTransaction(SPISettings(8000000, MSBFIRST, SPI_MODE0));
  digitalWrite(DC, HIGH); digitalWrite(TFT, LOW);
  for (int i = 0; i < 240 * 20; i++) { SPI.transfer(hi); SPI.transfer(lo); }
  digitalWrite(TFT, HIGH); SPI.endTransaction();
}
void setup() {
  Serial.begin(115200);
  pinMode(TFT, OUTPUT); digitalWrite(TFT, HIGH); pinMode(DC, OUTPUT); pinMode(CARD, OUTPUT); digitalWrite(CARD, HIGH);
  pinMode(RST, OUTPUT); digitalWrite(RST, LOW); delay(1); digitalWrite(RST, HIGH); delay(120);
  SPI.begin();
  command(0x11); delay(120); command(0x3A); data(0x55, 0, 0, 0, 1); command(0x21); command(0x29);
  bar(0, 0xF8, 0x00);
  if (!SD.begin(CARD)) { Serial.println("no card"); return; }
  File log = SD.open("log.csv", FILE_WRITE);
  for (int i = 0; i < 100; i++) { log.print(i); log.print(','); log.println(i * i % 97); }
  log.close();
  bar(40, 0x07, 0xE0);
  File back = SD.open("log.csv");
  unsigned long n = 0, sum = 0;
  while (back.available()) { sum = sum * 31 + back.read(); n++; }
  Serial.print("log "); Serial.print(n); Serial.print(" bytes, sum "); Serial.println(sum, HEX);
  bar(80, 0x00, 0x1F);
  Serial.print("done at "); Serial.println(millis());
}
void loop() {}
