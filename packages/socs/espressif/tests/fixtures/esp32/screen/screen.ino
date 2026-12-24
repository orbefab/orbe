// Draws on a 240x240 ST7789 and reads and writes files on an SD card, both on SPI's own pins.
#include <Adafruit_ST7789.h>
#include <SD.h>

Adafruit_ST7789 tft(15, 2, 4);
uint16_t image[16 * 16];

void setup() {
  Serial.begin(115200);
  pinMode(5, OUTPUT);
  digitalWrite(5, HIGH);
  for (int i = 0; i < 256; i++) image[i] = i * 257 + 1;
  tft.init(240, 240);
  tft.fillScreen(ST77XX_BLUE);
  tft.fillRect(20, 30, 60, 50, ST77XX_RED);
  tft.drawRGBBitmap(100, 120, image, 16, 16);
  tft.drawPixel(239, 239, 0x1234);

  Serial.printf("card: %d\n", SD.begin(5));
  Serial.printf("type %d, %llu bytes\n", SD.cardType(), SD.cardSize());
  File file = SD.open("/HELLO.TXT");
  Serial.printf("read: %s\n", file.readString().c_str());
  file.close();
  file = SD.open("/NEW.TXT", FILE_WRITE);
  for (int i = 0; i < 300; i++) file.printf("%03d\n", i);
  file.close();
  file = SD.open("/NEW.TXT");
  int right = 0;
  for (int i = 0; i < 300; i++) right += file.parseInt() == i;
  Serial.printf("wrote %u, %d right\n", (unsigned)file.size(), right);
  file.close();
  tft.fillRect(200, 10, 8, 8, ST77XX_WHITE);
  Serial.println("done");
}

void loop() {}
