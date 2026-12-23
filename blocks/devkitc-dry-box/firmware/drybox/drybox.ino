// The controller of a filament dry box, on an ESP32-S3. A BME280 reads the air in the box, a color
// screen shows how damp it is, and a fan blows the air through the drying beads. At 40 % the screen
// turns red and the fan starts, and it runs until the air is down to 20 %. The gap between the two
// keeps the fan from starting and stopping all the time.
#include <Adafruit_BME280.h>
#include <Adafruit_ST7789.h>
#include <SPI.h>
#include <Wire.h>
#include <lvgl.h>

const int LCD_CLK = 12, LCD_DIN = 11, LCD_CS = 10, LCD_DC = 4, LCD_RST = 5, LCD_BL = 6;
const int SDA_PIN = 8, SCL_PIN = 9;
const int FAN = 7;

const int DRY = 20, DAMP = 40;   // the fan stops at 20 % of humidity and starts at 40 %
const int READ_EVERY_MS = 500;   // the air in a box changes slowly
const int SIZE = 240, BUF_ROWS = 24;

LV_FONT_DECLARE(digits_76);

Adafruit_ST7789 tft(LCD_CS, LCD_DC, LCD_RST);
Adafruit_BME280 air;
static uint16_t buf[SIZE * BUF_ROWS];
static lv_display_t *display;
static lv_obj_t *arc, *number, *percent, *state, *warmth, *fan_label;

static void flush(lv_display_t *d, const lv_area_t *a, uint8_t *pixels)
{
  const int w = a->x2 - a->x1 + 1, h = a->y2 - a->y1 + 1;
  tft.startWrite();
  tft.setAddrWindow(a->x1, a->y1, w, h);
  tft.writePixels((uint16_t *)pixels, w * h);
  tft.endWrite();
  lv_display_flush_ready(d);
}

static lv_obj_t *make_label(const lv_font_t *font, uint32_t color, int x, int y)
{
  lv_obj_t *label = lv_label_create(lv_screen_active());
  lv_obj_set_style_text_font(label, font, 0);
  lv_obj_set_style_text_color(label, lv_color_hex(color), 0);
  lv_obj_align(label, LV_ALIGN_CENTER, x, y);
  lv_label_set_text(label, "");
  return label;
}

static void build()
{
  lv_obj_set_style_bg_color(lv_screen_active(), lv_color_hex(0x0a0f16), 0);
  lv_obj_set_style_bg_opa(lv_screen_active(), LV_OPA_COVER, 0);
  arc = lv_arc_create(lv_screen_active());
  lv_obj_set_size(arc, 216, 216);
  lv_obj_align(arc, LV_ALIGN_CENTER, 0, 6);
  lv_arc_set_range(arc, 0, 60);
  lv_obj_remove_style(arc, nullptr, LV_PART_KNOB);
  lv_obj_set_style_arc_width(arc, 18, LV_PART_MAIN);
  lv_obj_set_style_arc_width(arc, 18, LV_PART_INDICATOR);
  lv_obj_set_style_arc_rounded(arc, true, LV_PART_MAIN);
  lv_obj_set_style_arc_rounded(arc, true, LV_PART_INDICATOR);
  lv_obj_set_style_arc_color(arc, lv_color_hex(0x202a37), LV_PART_MAIN);
  number = make_label(&digits_76, 0xffffff, -14, -16);
  percent = make_label(&lv_font_montserrat_28, 0xffffff, 54, -30);
  lv_label_set_text(percent, "%");
  state = make_label(&lv_font_montserrat_24, 0xffffff, 0, 42);
  warmth = make_label(&lv_font_montserrat_20, 0x9fb0c6, -38, 98);
  fan_label = make_label(&lv_font_montserrat_20, 0x9fb0c6, 42, 98);
}

// LVGL draws a label again even when it gets the text it already shows, so this leaves it alone then.
static void set_text(lv_obj_t *label, const char *text)
{
  if (strcmp(lv_label_get_text(label), text) != 0) lv_label_set_text(label, text);
}

static void show(int damp, int degrees, bool fan)
{
  static uint32_t shown_color = 0;
  const uint32_t color = damp <= DRY ? 0x2fd6a3 : damp < DAMP ? 0xffb020 : 0xff4438;
  if (color != shown_color) {
    shown_color = color;
    lv_obj_set_style_arc_color(arc, lv_color_hex(color), LV_PART_INDICATOR);
    lv_obj_set_style_text_color(state, lv_color_hex(color), 0);
  }
  lv_arc_set_value(arc, damp);
  char text[16];
  snprintf(text, sizeof text, "%d", damp);
  set_text(number, text);
  snprintf(text, sizeof text, "%d\xC2\xB0""C", degrees);
  set_text(warmth, text);
  set_text(state, damp <= DRY ? "dry" : damp >= DAMP ? "too damp" : fan ? "drying" : "still fine");
  set_text(fan_label, fan ? "fan on" : "fan off");
  lv_refr_now(display);
}

void setup()
{
  Serial.begin(115200);
  pinMode(FAN, OUTPUT);
  digitalWrite(FAN, LOW);
  pinMode(LCD_BL, OUTPUT);
  digitalWrite(LCD_BL, LOW);
  SPI.begin(LCD_CLK, -1, LCD_DIN);
  tft.init(SIZE, SIZE);
  tft.setSPISpeed(40000000);
  tft.setRotation(2);
  Wire.begin(SDA_PIN, SCL_PIN);
  if (!air.begin(0x76)) {
    Serial.println("no BME280");
    for (;;) delay(1000);
  }
  lv_init();
  lv_tick_set_cb([]() -> uint32_t { return millis(); });
  display = lv_display_create(SIZE, SIZE);
  lv_display_set_buffers(display, buf, nullptr, sizeof(buf), LV_DISPLAY_RENDER_MODE_PARTIAL);
  lv_display_set_flush_cb(display, flush);
  build();
}

void loop()
{
  static int shown_damp = -1, shown_degrees = -100;
  static bool fan = false;
  const int damp = lroundf(air.readHumidity()), degrees = lroundf(air.readTemperature());
  if (damp >= DAMP) fan = true;
  if (damp <= DRY) fan = false;
  digitalWrite(FAN, fan);
  if (damp != shown_damp || degrees != shown_degrees) {
    shown_damp = damp;
    shown_degrees = degrees;
    show(damp, degrees, fan);
    digitalWrite(LCD_BL, HIGH);
    Serial.printf("damp=%d fan=%s\n", damp, fan ? "on" : "off");
  }
  delay(READ_EVERY_MS);
}
