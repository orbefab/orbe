// A 466 by 466 CO5300 screen through Arduino_GFX, as Waveshare's own sketches set it up. Each step
// prints its name once it shows, and then holds still.
#include <Arduino_GFX_Library.h>

Arduino_DataBus *bus = new Arduino_ESP32QSPI(12, 38, 4, 5, 6, 7);
Arduino_CO5300 *gfx = new Arduino_CO5300(bus, 1, 0, 466, 466, 6, 0, 0, 0);

void say(const char *what) {
  Serial.println(what);
  delay(20);
}

void setup() {
  Serial.begin(115200);
  gfx->begin();
  // Red, green, blue and white quarters, from the top left.
  gfx->fillRect(0, 0, 233, 233, RGB565_RED);
  gfx->fillRect(233, 0, 233, 233, RGB565_GREEN);
  gfx->fillRect(0, 233, 233, 233, RGB565_BLUE);
  gfx->fillRect(233, 233, 233, 233, RGB565_WHITE);
  say("picture");
  gfx->setBrightness(127);
  say("half light");
  gfx->displayOff();
  say("asleep");
  gfx->displayOn();
  say("awake");
  gfx->fillScreen(RGB565_BLACK);
  gfx->setTextColor(RGB565_WHITE);
  gfx->setTextSize(4);
  gfx->setCursor(180, 220);
  gfx->print("Hey");
  say("text");
  gfx->setRotation(2);
  say("turned");
}

void loop() {
  delay(1000);
}
