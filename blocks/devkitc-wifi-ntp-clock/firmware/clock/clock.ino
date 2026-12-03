// Joins the WPA2 network "orbe-lab", sets the clock over SNTP from pool.ntp.org and draws the
// UTC date and time on a 128 x 64 SSD1306 OLED on Wire's default pins, GPIO8 (SDA) and GPIO9
// (SCL). A whole frame is 1 KB over I2C, so the sketch sends one when it first knows the time
// and after that only the characters that change, when the minute changes.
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
bool asked = false;

// What the panel shows: the date at the top, and the time in large type.
char top[16];
char big[8];

// Sends columns col0 to col1 of pages page0 to page1 from the buffer to the panel.
void send(uint8_t page0, uint8_t page1, uint8_t col0, uint8_t col1) {
  display.ssd1306_command(SSD1306_PAGEADDR);
  display.ssd1306_command(page0);
  display.ssd1306_command(page1);
  display.ssd1306_command(SSD1306_COLUMNADDR);
  display.ssd1306_command(col0);
  display.ssd1306_command(col1);
  uint8_t *buffer = display.getBuffer();
  Wire.setClock(400000);
  for (int page = page0; page <= page1; page++) {
    for (int col = col0; col <= col1; col += 64) {
      int count = min(64, col1 - col + 1);
      Wire.beginTransmission(0x3C);
      Wire.write(0x40);
      Wire.write(buffer + page * 128 + col, count);
      Wire.endTransmission();
    }
  }
  Wire.setClock(100000);
}

// Changes the text `was` at (x, y) in type `size` to `text`, and sends the characters that
// differ, a cell 6 * size wide and 8 * size high each.
void change(char *was, const char *text, int x, int y, int size) {
  int first = -1;
  int last = -1;
  for (int i = 0; was[i] != 0 || text[i] != 0; i++) {
    char old = i < (int)strlen(was) ? was[i] : 0;
    char now = i < (int)strlen(text) ? text[i] : 0;
    if (old != now) {
      if (first < 0) {
        first = i;
      }
      last = i;
    }
  }
  if (first < 0) {
    return;
  }
  int cell = 6 * size;
  display.fillRect(x + first * cell, y, (last - first + 1) * cell, 8 * size, SSD1306_BLACK);
  display.setTextSize(size);
  display.setCursor(x + first * cell, y);
  for (int i = first; i <= last && text[i] != 0; i++) {
    display.write(text[i]);
  }
  send(y / 8, (y + 8 * size - 1) / 8, x + first * cell, x + (last + 1) * cell - 1);
  strcpy(was, text);
}

void setup() {
  Serial.begin(115200);
  // The module holds RES# low through 4.7 kohm and 10 uF for about 76 ms after power-on.
  delay(100);
  if (!display.begin(SSD1306_SWITCHCAPVCC, 0x3C)) {
    Serial.println("no display");
  }
  // The panel's memory holds noise at power-on, so it stays dark until the first whole frame.
  display.ssd1306_command(SSD1306_DISPLAYOFF);
  display.setTextColor(SSD1306_WHITE);
  WiFi.mode(WIFI_STA);
  WiFi.begin(ssid, password);
}

void loop() {
  bool up = WiFi.status() == WL_CONNECTED;
  if (up != linked) {
    linked = up;
    if (up) {
      Serial.println("joined " + WiFi.localIP().toString());
      // SNTP sends its first request up to 5 s after it starts, and one sent before the board
      // has an address waits 15 s for the next, so it starts once the board has joined.
      if (!asked) {
        asked = true;
        configTime(0, 0, "pool.ntp.org");
      }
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
    if (big[0] == 0) {
      strcpy(top, date);
      strcpy(big, clock);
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
      display.ssd1306_command(SSD1306_DISPLAYON);
    } else {
      change(top, date, 0, 0, 1);
      change(big, clock, 19, 24, 3);
    }
  }
  delay(50);
}
