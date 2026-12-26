#include <SPI.h>
#include <Adafruit_GFX.h>
#include <Adafruit_ST7789.h>

// SPI2 on GPIO12 (SCK) to CLK and GPIO11 (MOSI) to DIN. The library drives CS on GPIO10.
const int TFT_SCK = 12;
const int TFT_MISO = 13;
const int TFT_MOSI = 11;
const int TFT_CS = 10;
const int TFT_DC = 4;
const int TFT_RST = 5;
const int TFT_BL = 6;

Adafruit_ST7789 tft(TFT_CS, TFT_DC, TFT_RST);

void setup() {
  pinMode(TFT_BL, OUTPUT);
  digitalWrite(TFT_BL, HIGH);
  SPI.begin(TFT_SCK, TFT_MISO, TFT_MOSI);
  tft.init(240, 240);
  // Upright with the module's header at the bottom.
  tft.setRotation(2);
  // The frame memory powers on with random pixels, so clear it first.
  tft.fillScreen(ST77XX_BLACK);
  tft.fillRect(20, 20, 60, 60, ST77XX_RED);
  tft.fillRect(90, 20, 60, 60, ST77XX_GREEN);
  tft.fillRect(160, 20, 60, 60, ST77XX_BLUE);
  tft.setTextColor(ST77XX_WHITE);
  tft.setTextSize(4);
  tft.setCursor(60, 140);
  tft.print(F("Hello"));
}

void loop() {
}
