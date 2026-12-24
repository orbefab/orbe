// Colors to one LED on GPIO4 with the core's own call, and to a strip of 30 on GPIO18.
#include <Adafruit_NeoPixel.h>

Adafruit_NeoPixel strip(30, 18, NEO_GRB + NEO_KHZ800);

void setup() {
  Serial.begin(115200);
  rgbLedWrite(4, 0x81, 0x00, 0xff);
  strip.begin();
  for (int i = 0; i < strip.numPixels(); i++) {
    strip.setPixelColor(i, strip.Color(i, 255 - i, 0x55));
  }
  unsigned long start = micros();
  strip.show();
  Serial.printf("30 pixels in %lu us\n", micros() - start);
  strip.fill(strip.Color(1, 2, 3));
  strip.show();
  rgbLedWrite(4, 0, 0, 0);
  Serial.println("done");
}

void loop() {}
