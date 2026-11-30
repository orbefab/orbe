// Joins the WPA2 network "orbe-lab", sets the clock over SNTP from pool.ntp.org and draws the
// UTC date and time on a 128 x 64 SSD1306 OLED on Wire's default pins, GPIO8 (SDA) and GPIO9
// (SCL). The screen redraws only when the minute changes, since each frame is 1 KB over I2C.
#include <WiFi.h>
#include <Wire.h>
#include <Adafruit_GFX.h>
#include <Adafruit_SSD1306.h>
#include <time.h>

Adafruit_SSD1306 display(128, 64, &Wire, -1);

const char *ssid = "orbe-lab";
const char *password = "breadboard";

int shown = -1;
bool linked = false;

void draw(const char *top, const char *big) {
  display.clearDisplay();
  display.setTextSize(1);
  display.setCursor(0, 0);
  display.print(top);
  display.setTextSize(3);
  display.setCursor(19, 24);
  display.print(big);
  display.setTextSize(1);
  display.setCursor(0, 56);
  display.print("UTC");
  display.display();
}

void setup() {
  Serial.begin(115200);
  // The module holds RES# low through 4.7 kohm and 10 uF for about 76 ms after power-on.
  delay(100);
  if (!display.begin(SSD1306_SWITCHCAPVCC, 0x3C)) {
    Serial.println("no display");
  }
  display.setTextColor(SSD1306_WHITE);
  draw(ssid, "--:--");
  WiFi.mode(WIFI_STA);
  WiFi.begin(ssid, password);
  configTime(0, 0, "pool.ntp.org");
}

void loop() {
  bool up = WiFi.status() == WL_CONNECTED;
  if (up != linked) {
    linked = up;
    if (up) {
      Serial.println("joined " + WiFi.localIP().toString());
    } else {
      Serial.println("left");
    }
  }
  struct tm now;
  if (getLocalTime(&now, 0) && now.tm_min != shown) {
    shown = now.tm_min;
    char date[16];
    char clock[8];
    strftime(date, sizeof(date), "%Y-%m-%d", &now);
    strftime(clock, sizeof(clock), "%H:%M", &now);
    Serial.printf("%s %s\n", date, clock);
    draw(date, clock);
  }
  delay(50);
}
