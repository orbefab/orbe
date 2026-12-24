// Reads a BME280 at 0x76 and shows it on an SSD1306 at 0x3c, both on Wire's own pins.
#include <Adafruit_BME280.h>
#include <Adafruit_SSD1306.h>

Adafruit_BME280 bme;
Adafruit_SSD1306 display(128, 64, &Wire, -1);

void setup() {
  Serial.begin(115200);
  Serial.printf("sensor: %d\n", bme.begin(0x76));
  Serial.printf("display: %d\n", display.begin(SSD1306_SWITCHCAPVCC, 0x3C));
  for (int i = 0; i < 2; i++) {
    float t = bme.readTemperature(), p = bme.readPressure(), h = bme.readHumidity();
    Serial.printf("%.2f C, %.2f Pa, %.2f %%\n", t, p, h);
    display.clearDisplay();
    display.setTextColor(SSD1306_WHITE);
    display.setCursor(0, 0);
    display.printf("%.1f C\n%.0f %%", t, h);
    display.fillRect(100, 40, 20, 10, SSD1306_WHITE);
    display.display();
  }
  uint32_t sum = 0;
  for (int i = 0; i < 1024; i++) sum = sum * 31 + display.getBuffer()[i];
  Serial.printf("shown: %08x\n", sum);
  Serial.println("done");
}

void loop() {}
