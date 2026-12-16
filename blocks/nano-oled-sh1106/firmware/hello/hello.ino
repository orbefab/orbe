#include <Wire.h>
#include <Adafruit_GFX.h>
#include <Adafruit_SH110X.h>

// Wire turns on the ATmega's internal pull-ups, which push current from 5 V into the module's
// 3.3 V rail through its own 4.7 kohm pull-ups. The panel sleeps until begin() turns it on, so
// the rail carries almost no load, and its regulator cannot pull it back down: through begin()'s
// 100 ms wait it would climb past the SH1106's 3.6 V. begin() draws its splash right after it
// starts Wire, and each drawing starts with startWrite(), so this display turns the internal
// pull-ups off there, and the module's own pull-ups hold the bus.
class Display : public Adafruit_SH1106G {
public:
  using Adafruit_SH1106G::Adafruit_SH1106G;
  void startWrite() override {
    digitalWrite(SDA, LOW);
    digitalWrite(SCL, LOW);
  }
};

// 128 x 64 on Wire. The module holds RES with its own pull-up and capacitor, and its header has
// no RES pin, so the library drives no reset pin.
Display display(128, 64, &Wire, -1);

void setup() {
  // The module's 4.7 kohm and 10 uF hold RES low for about 75 ms after power-on.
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
