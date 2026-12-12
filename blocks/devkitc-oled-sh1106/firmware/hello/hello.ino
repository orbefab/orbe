#include <Wire.h>
#include <Adafruit_GFX.h>
#include <Adafruit_SH110X.h>

// 128 x 64 on Wire, GPIO8 (SDA) and GPIO9 (SCL), with RES on GPIO4.
Adafruit_SH1106G display(128, 64, &Wire, 4);

void setup() {
  // begin() pulls RES low for 10 ms before the init, as the SH1106 needs after power-on.
  display.begin(0x3C, true);
  display.clearDisplay();
  display.drawRect(0, 0, 128, 64, SH110X_WHITE);
  display.setTextSize(2);
  display.setTextColor(SH110X_WHITE);
  display.setCursor(8, 8);
  display.print(F("Hello"));
  display.fillCircle(100, 42, 12, SH110X_WHITE);
  display.display();
}

void loop() {
}
