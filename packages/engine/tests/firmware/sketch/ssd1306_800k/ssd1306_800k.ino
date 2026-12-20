#include <Wire.h>
#include <Adafruit_GFX.h>
#include <Adafruit_SSD1306.h>

// The nano-oled Block's sketch with the bus at 800 kHz while the display draws, and 100 kHz
// after.
Adafruit_SSD1306 display(128, 64, &Wire, -1, 800000UL, 100000UL);

void setup() {
  // The module holds RES# low through 4.7 kohm and 10 uF for about 76 ms after power-on.
  delay(100);
  display.begin(SSD1306_SWITCHCAPVCC, 0x3C);
  display.clearDisplay();
  display.drawRect(0, 0, 128, 64, SSD1306_WHITE);
  display.setTextSize(2);
  display.setTextColor(SSD1306_WHITE);
  display.setCursor(8, 8);
  display.print(F("Hello"));
  display.fillCircle(100, 42, 12, SSD1306_WHITE);
  display.display();
}

void loop() {
}
