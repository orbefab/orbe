#include <Wire.h>
#include <Adafruit_GFX.h>
#include <Adafruit_SH110X.h>

// A 1.3 inch SH1106 module on Wire, GPIO8 (SDA) and GPIO9 (SCL), redrawn frame after frame.
// Each frame is a border, the frame's number and a bar as wide as the number, so every frame
// differs from the last. The sketch draws four and prints "frames 4".
Adafruit_SH1106G display(128, 64, &Wire, -1);

void setup() {
  Serial.begin(115200);
  // The module's 4.7 kohm and 10 uF hold RES low for about 75 ms after power-on.
  delay(100);
  display.begin(0x3C, true);
  display.setTextSize(2);
  display.setTextColor(SH110X_WHITE);
  for (int n = 1; n <= 4; n++) {
    display.clearDisplay();
    display.drawRect(0, 0, 128, 64, SH110X_WHITE);
    display.setCursor(8, 8);
    display.print(n);
    display.fillRect(8, 40, 28 * n, 12, SH110X_WHITE);
    display.display();
  }
  Serial.println("frames 4");
}

void loop() {
}
