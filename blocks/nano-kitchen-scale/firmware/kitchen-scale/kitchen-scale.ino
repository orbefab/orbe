// Kitchen scale: reads a 5 kg load cell through an HX711, shows grams on a 16x2 I2C LCD and
// zeroes when the tare button on D2 is pressed.
#include <HX711.h>
#include <LiquidCrystal_I2C.h>
#include <Wire.h>
#include <limits.h>
#include <math.h>

const int dtPin = 3;
const int sckPin = 4;
const int tarePin = 2;

// Nominal counts per gram for a 5 kg, 1.0 mV/V load cell at gain 128:
// 0.001 * 256 * 8388608 / 5000 = 429.4967. Calibrate with a known weight on a real bar.
const float COUNTS_PER_GRAM = 429.4967f;

HX711 scale;
LiquidCrystal_I2C lcd(0x27, 16, 2);

long shownGrams = LONG_MIN;
bool wasPressed = false;

void showGrams(long grams) {
  if (grams == shownGrams) {
    return;
  }
  shownGrams = grams;
  char line[17];
  snprintf_P(line, sizeof line, PSTR("%ld g           "), grams);
  lcd.setCursor(0, 1);
  lcd.print(line);
  Serial.println(grams);
}

void setup() {
  pinMode(tarePin, INPUT_PULLUP);
  Serial.begin(9600);
  lcd.init();
  lcd.backlight();
  lcd.setCursor(0, 0);
  lcd.print(F("Kitchen scale"));

  scale.begin(dtPin, sckPin);
  scale.set_scale(COUNTS_PER_GRAM);
  scale.tare(1);
  showGrams(0);
}

void loop() {
  bool pressed = digitalRead(tarePin) == LOW;
  if (pressed && !wasPressed) {
    scale.tare(1);
    shownGrams = LONG_MIN;
    showGrams(0);
  }
  wasPressed = pressed;

  if (scale.is_ready()) {
    long grams = lround(scale.get_units(1));
    showGrams(grams);
  }
  delay(10);
}
