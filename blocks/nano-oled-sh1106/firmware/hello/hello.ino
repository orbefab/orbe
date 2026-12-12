#include <Wire.h>
#include <Adafruit_GFX.h>
#include <Adafruit_SH110X.h>

// 128 x 64 on Wire. RES has its own pull-up and capacitor, so the library drives no reset pin.
Adafruit_SH1106G display(128, 64, &Wire, -1);

void setup() {
  // 4.7 kohm and 1 uF hold RES low for a few ms after power-on, which the SH1106 needs.
  delay(100);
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
