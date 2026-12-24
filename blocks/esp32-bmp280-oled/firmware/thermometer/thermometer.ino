// Shows the temperature from a GY-BMP280-3.3 on a 0.96 inch OLED, and looks for a new
// one every second. Both modules share the two I2C wires, GPIO32 (SDA) and GPIO33 (SCL).
#include <Wire.h>
#include <Adafruit_GFX.h>
#include <Adafruit_SSD1306.h>
#include <Adafruit_BMP280.h>

const int sdaPin = 32;
const int sclPin = 33;

Adafruit_SSD1306 display(128, 64, &Wire, -1);  // the module has no reset pin
Adafruit_BMP280 bmp;

void setup() {
  Serial.begin(115200);
  delay(100);  // the display module holds itself in reset for about 76 ms after power-on
  Wire.begin(sdaPin, sclPin);
  // display.begin() does not notice a screen that is missing, so ask for its address first.
  Wire.beginTransmission(0x3C);
  if (Wire.endTransmission() != 0 || !display.begin(SSD1306_SWITCHCAPVCC, 0x3C)) {
    Serial.println("no display");
    while (true) delay(1000);
  }
  display.cp437(true);  // so character 248 is the degree sign
  display.setTextColor(SSD1306_WHITE);

  // The GY-BMP280-3.3 answers at 0x76. Some other modules answer at 0x77.
  if (!bmp.begin(0x76)) {
    Serial.println("no BMP280");
    display.clearDisplay();
    display.setTextSize(2);
    display.setCursor(0, 24);
    display.print("no BMP280");
    display.display();
    while (true) delay(1000);
  }
}

void show(const char *reading) {
  display.clearDisplay();
  display.setTextSize(1);
  display.setCursor(0, 0);
  display.print("Temperature");
  display.setTextSize(3);
  display.setCursor(0, 24);
  display.print(reading);
  display.write(248);
  display.print("C");
  display.display();
}

void loop() {
  static char shown[8] = "";
  char reading[8];
  snprintf(reading, sizeof(reading), "%.1f", bmp.readTemperature());
  if (strcmp(reading, shown) != 0) {  // draw only a new reading
    strcpy(shown, reading);
    show(reading);
    Serial.printf("%s C\n", reading);
  }
  delay(1000);
}
