#include <Wire.h>
#include <Adafruit_GFX.h>
#include <Adafruit_SH110X.h>

// Wire.begin(), which begin() calls, turns on the Nano's internal pull-ups to 5 V. Through the
// module's own pull-ups they would lift its 3.3 V rail past the SH1106's rating while the panel
// sleeps. begin() draws its splash through startWrite() right after Wire.begin(), so this turns
// them off there, and the module's pull-ups alone hold the bus at 3.3 V.
class Sh1106 : public Adafruit_SH1106G {
public:
  using Adafruit_SH1106G::Adafruit_SH1106G;
  void startWrite() override {
    digitalWrite(SDA, LOW);
    digitalWrite(SCL, LOW);
  }
};

// 128 x 64 on Wire, A4 (SDA) and A5 (SCL). The module holds RES with its own pull-up and
// capacitor, and its header has no RES pin, so the library drives no reset pin.
Sh1106 display(128, 64, &Wire, -1);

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
