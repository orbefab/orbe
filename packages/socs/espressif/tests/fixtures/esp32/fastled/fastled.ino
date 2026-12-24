// Colors to a strip of 10 on GPIO18 with FastLED, which has its own RMT encoder.
#include <FastLED.h>

CRGB leds[10];

void setup() {
  Serial.begin(115200);
  FastLED.addLeds<WS2812B, 18, GRB>(leds, 10);
  for (int i = 0; i < 10; i++) leds[i] = CRGB(i, 255 - i, 0x55);
  FastLED.show();
  delay(20);
  fill_solid(leds, 10, CRGB(1, 2, 3));
  FastLED.show();
  delay(20);
  Serial.println("done");
}

void loop() {}
