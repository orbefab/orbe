// A thermostat on the round screen of the Guition JC3636K718, an ESP32-S3 device. Turn the ring to
// set the temperature. The room's temperature comes over Wi-Fi from a sensor in the house, on the
// MQTT topic home/room/temperature, and the thermostat asks for heat on home/room/heat. Each
// change draws only the parts of the screen that look different, so the ring always answers at once.
#include <WiFi.h>
#include <mqtt_client.h>
#include <lvgl.h>
#include "driver/spi_master.h"
#include "esp_heap_caps.h"
#include "esp_lcd_panel_io.h"

const char *WIFI_NAME = "orbe-lab";
const char *WIFI_PASSWORD = "breadboard";
const char *BROKER = "mqtt://mqtt.orbe.test";
const char *ROOM_TOPIC = "home/room/temperature";
const char *HEAT_TOPIC = "home/room/heat";

constexpr int CW_PIN = 1, CCW_PIN = 2;
constexpr int LCD_SCK = 11, LCD_CS = 12, LCD_D0 = 13, LCD_D1 = 14, LCD_D2 = 15, LCD_D3 = 16;
constexpr int LCD_RST = 17, LCD_BL = 21;
constexpr int LCD_SIZE = 360, BUF_ROWS = 20;
constexpr int RING_PIN = 0, RING_LEDS = 12;

// Temperatures are in tenths of a degree.
constexpr int LOWEST = 100, HIGHEST = 300, CLICK = 5;
constexpr int UNKNOWN = -1000;
constexpr int ARC_FROM = 135, ARC_SPAN = 270;

LV_FONT_DECLARE(digits_100);

static esp_lcd_panel_io_handle_t io;
static lv_display_t *display;
static lv_obj_t *track, *heat_arc, *set_dot, *room_dot, *set_label, *set_unit, *room_label, *state_label;
static esp_mqtt_client_handle_t mqtt;
static rmt_data_t ring_bits[RING_LEDS * 24];

static portMUX_TYPE click_lock = portMUX_INITIALIZER_UNLOCKED;   // a click can come while the loop takes the count
static volatile int clicks;
static volatile uint32_t last_click[2];
static volatile int heard = UNKNOWN;     // the last room temperature that came in
static volatile bool broker;             // the MQTT broker answers

static int wanted = 190;
static int room = UNKNOWN;
static bool heating, online;

static void IRAM_ATTR click(int k, int step)
{
  uint32_t now = micros();
  if (now - last_click[k] < 5000) return;
  last_click[k] = now;
  portENTER_CRITICAL_ISR(&click_lock);
  clicks += step;
  portEXIT_CRITICAL_ISR(&click_lock);
}
static void IRAM_ATTR cw_isr() { click(0, 1); }
static void IRAM_ATTR ccw_isr() { click(1, -1); }
static int take_clicks()
{
  portENTER_CRITICAL(&click_lock);
  const int turned = clicks;
  clicks = 0;
  portEXIT_CRITICAL(&click_lock);
  return turned;
}

static void lcd_command(uint8_t cmd, const uint8_t *data, size_t len)
{
  ESP_ERROR_CHECK(esp_lcd_panel_io_tx_param(io, (int)(0x02u << 24 | (uint32_t)cmd << 8), data, len));
}

static bool flush_done(esp_lcd_panel_io_handle_t, esp_lcd_panel_io_event_data_t *, void *ctx)
{
  lv_display_flush_ready((lv_display_t *)ctx);
  return false;
}

static void flush(lv_display_t *d, const lv_area_t *area, uint8_t *pixels)
{
  lv_draw_sw_rgb565_swap(pixels, lv_area_get_size(area));
  const uint8_t cols[4] = {(uint8_t)(area->x1 >> 8), (uint8_t)area->x1, (uint8_t)(area->x2 >> 8), (uint8_t)area->x2};
  const uint8_t rows[4] = {(uint8_t)(area->y1 >> 8), (uint8_t)area->y1, (uint8_t)(area->y2 >> 8), (uint8_t)area->y2};
  lcd_command(0x2a, cols, 4);
  lcd_command(0x2b, rows, 4);
  ESP_ERROR_CHECK(esp_lcd_panel_io_tx_color(io, (int)(0x32u << 24 | 0x2cu << 8), pixels, lv_area_get_size(area) * 2));
}

static void lcd_begin()
{
  pinMode(LCD_BL, OUTPUT);
  digitalWrite(LCD_BL, LOW);
  spi_bus_config_t bus = {};
  bus.sclk_io_num = LCD_SCK;
  bus.data0_io_num = LCD_D0;
  bus.data1_io_num = LCD_D1;
  bus.data2_io_num = LCD_D2;
  bus.data3_io_num = LCD_D3;
  bus.data4_io_num = bus.data5_io_num = bus.data6_io_num = bus.data7_io_num = -1;
  bus.max_transfer_sz = LCD_SIZE * BUF_ROWS * 2;
  ESP_ERROR_CHECK(spi_bus_initialize(SPI2_HOST, &bus, SPI_DMA_CH_AUTO));
  esp_lcd_panel_io_spi_config_t config = {};
  config.cs_gpio_num = LCD_CS;
  config.dc_gpio_num = -1;
  config.pclk_hz = 40 * 1000 * 1000;
  config.trans_queue_depth = 4;
  config.lcd_cmd_bits = 32;
  config.lcd_param_bits = 8;
  config.flags.quad_mode = 1;
  ESP_ERROR_CHECK(esp_lcd_new_panel_io_spi((esp_lcd_spi_bus_handle_t)SPI2_HOST, &config, &io));
  pinMode(LCD_RST, OUTPUT);
  digitalWrite(LCD_RST, LOW);
  delay(10);
  digitalWrite(LCD_RST, HIGH);
  delay(120);
  lcd_command(0x11, nullptr, 0);
  delay(120);
  const uint8_t madctl = 0x00, colmod = 0x55;
  lcd_command(0x36, &madctl, 1);
  lcd_command(0x3a, &colmod, 1);
  lcd_command(0x21, nullptr, 0);
  lcd_command(0x29, nullptr, 0);
}

static void ring_show(int r, int g, int b)
{
  rmt_data_t *bit = ring_bits;
  const uint8_t grb[3] = {(uint8_t)g, (uint8_t)r, (uint8_t)b};
  for (int k = 0; k < RING_LEDS; k++) {
    for (uint8_t v : grb) {
      for (int n = 7; n >= 0; n--, bit++) {
        const bool one = v >> n & 1;
        bit->level0 = 1;
        bit->duration0 = one ? 8 : 4;
        bit->level1 = 0;
        bit->duration1 = one ? 4 : 8;
      }
    }
  }
  rmtWrite(RING_PIN, ring_bits, RING_LEDS * 24, RMT_WAIT_FOR_EVER);
}

static lv_obj_t *make_arc(int size, int width, uint32_t color)
{
  lv_obj_t *arc = lv_arc_create(lv_screen_active());
  lv_obj_set_size(arc, size, size);
  lv_obj_center(arc);
  lv_obj_remove_style(arc, nullptr, LV_PART_KNOB);
  lv_obj_remove_flag(arc, LV_OBJ_FLAG_CLICKABLE);
  lv_arc_set_rotation(arc, ARC_FROM);
  lv_arc_set_bg_angles(arc, 0, ARC_SPAN);
  lv_obj_set_style_arc_opa(arc, LV_OPA_TRANSP, LV_PART_MAIN);
  lv_obj_set_style_arc_width(arc, width, LV_PART_INDICATOR);
  lv_obj_set_style_arc_rounded(arc, true, LV_PART_INDICATOR);
  lv_obj_set_style_arc_color(arc, lv_color_hex(color), LV_PART_INDICATOR);
  return arc;
}

static lv_obj_t *make_dot(int size, uint32_t color)
{
  lv_obj_t *dot = lv_obj_create(lv_screen_active());
  lv_obj_remove_style_all(dot);
  lv_obj_set_size(dot, size, size);
  lv_obj_set_style_radius(dot, LV_RADIUS_CIRCLE, 0);
  lv_obj_set_style_bg_color(dot, lv_color_hex(color), 0);
  lv_obj_set_style_bg_opa(dot, LV_OPA_COVER, 0);
  return dot;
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

static int angle_of(int tenths) { return (constrain(tenths, LOWEST, HIGHEST) - LOWEST) * ARC_SPAN / (HIGHEST - LOWEST); }

static void place_dot(lv_obj_t *dot, int tenths)
{
  const float a = (ARC_FROM + angle_of(tenths)) * (float)M_PI / 180;
  lv_obj_align(dot, LV_ALIGN_CENTER, lroundf(cosf(a) * 151), lroundf(sinf(a) * 151));
}

static void build()
{
  lv_obj_set_style_bg_color(lv_screen_active(), lv_color_hex(0x0b0d12), 0);
  lv_obj_set_style_bg_opa(lv_screen_active(), LV_OPA_COVER, 0);
  track = make_arc(320, 18, 0x272b35);
  lv_arc_set_angles(track, 0, ARC_SPAN);
  heat_arc = make_arc(320, 18, 0xff6a13);
  room_dot = make_dot(18, 0xaeb6c6);
  set_dot = make_dot(30, 0xffffff);
  set_label = make_label(&digits_100, 0xffffff, -8, -14);
  set_unit = make_label(&lv_font_montserrat_28, 0xffffff, 112, -42);
  lv_label_set_text(set_unit, "\xC2\xB0");
  room_label = make_label(&lv_font_montserrat_28, 0xaeb6c6, 0, 62);
  state_label = make_label(&lv_font_montserrat_24, 0x7d8799, 0, 116);
}

// LVGL draws a label or an arc again even when it is set to what it already shows. These two leave
// it alone then.
static void set_text(lv_obj_t *label, const char *text)
{
  if (strcmp(lv_label_get_text(label), text) != 0) lv_label_set_text(label, text);
}

static void show_heating(bool on, bool first)
{
  static bool shown = false;
  if (on == shown && !first) return;
  shown = on;
  lv_obj_set_style_arc_color(heat_arc, lv_color_hex(on ? 0xff6a13 : 0x4d5a75), LV_PART_INDICATOR);
  if (on) ring_show(255, 72, 4);
  else ring_show(16, 22, 34);
}

static void show(bool first = false)
{
  char text[24];
  snprintf(text, sizeof text, "%d.%d", wanted / 10, wanted % 10);
  set_text(set_label, text);
  place_dot(set_dot, wanted);
  const bool known = room != UNKNOWN;
  // The minus sign stands on its own, since -0.5 has no whole degree to carry it.
  snprintf(text, sizeof text, "room %s%d.%d\xC2\xB0", room < 0 ? "-" : "", abs(room) / 10, abs(room) % 10);
  set_text(room_label, known ? text : "room --");
  place_dot(room_dot, known ? room : wanted);
  lv_arc_set_angles(heat_arc, angle_of(min(known ? room : wanted, wanted)), angle_of(wanted));
  set_text(state_label, !online ? "no Wi-Fi" : heating ? "heating" : "resting");
  const lv_color_t color = lv_color_hex(heating && online ? 0xff8b3d : 0x7d8799);
  if (!lv_color_eq(color, lv_obj_get_style_text_color(state_label, 0))) lv_obj_set_style_text_color(state_label, color, 0);
  show_heating(heating, first);
  lv_refr_now(display);
}

static void on_mqtt(void *, esp_event_base_t, int32_t id, void *data)
{
  esp_mqtt_event_handle_t event = (esp_mqtt_event_handle_t)data;
  if (id == MQTT_EVENT_CONNECTED) {
    broker = true;
    esp_mqtt_client_subscribe_single(event->client, ROOM_TOPIC, 1);
  } else if (id == MQTT_EVENT_DISCONNECTED) {
    broker = false;
  } else if (id == MQTT_EVENT_DATA) {
    // A sensor that has dropped out can send a word, such as "unavailable". That is no temperature.
    char text[12] = {}, *end;
    memcpy(text, event->data, min(event->data_len, 11));
    const float degrees = strtof(text, &end);
    heard = end != text && degrees > -60 && degrees < 100 ? (int)lroundf(degrees * 10) : UNKNOWN;
  }
}

void setup()
{
  Serial.begin(115200);
  rmtInit(RING_PIN, RMT_TX_MODE, RMT_MEM_NUM_BLOCKS_1, 10000000);
  lcd_begin();
  lv_init();
  lv_tick_set_cb([]() -> uint32_t { return millis(); });
  display = lv_display_create(LCD_SIZE, LCD_SIZE);
  const size_t bytes = LCD_SIZE * BUF_ROWS * 2;
  void *buf1 = heap_caps_malloc(bytes, MALLOC_CAP_DMA), *buf2 = heap_caps_malloc(bytes, MALLOC_CAP_DMA);
  if (!buf1 || !buf2) {
    Serial.println("no memory for the screen");
    for (;;) delay(1000);
  }
  lv_display_set_buffers(display, buf1, buf2, bytes, LV_DISPLAY_RENDER_MODE_PARTIAL);
  lv_display_set_flush_cb(display, flush);
  esp_lcd_panel_io_callbacks_t callbacks = {};
  callbacks.on_color_trans_done = flush_done;
  ESP_ERROR_CHECK(esp_lcd_panel_io_register_event_callbacks(io, &callbacks, display));
  build();
  show(true);
  digitalWrite(LCD_BL, HIGH);
  pinMode(CW_PIN, INPUT_PULLUP);
  pinMode(CCW_PIN, INPUT_PULLUP);
  attachInterrupt(CW_PIN, cw_isr, FALLING);
  attachInterrupt(CCW_PIN, ccw_isr, FALLING);

  WiFi.mode(WIFI_STA);
  WiFi.begin(WIFI_NAME, WIFI_PASSWORD);
  esp_mqtt_client_config_t config = {};
  config.broker.address.uri = BROKER;
  config.credentials.client_id = "thermostat";
  config.network.reconnect_timeout_ms = 1000;
  mqtt = esp_mqtt_client_init(&config);
  esp_mqtt_client_register_event(mqtt, MQTT_EVENT_ANY, on_mqtt, nullptr);
}

void loop()
{
  static bool was_online = false, told = false, joined = false, heard_once = false;
  const bool wifi = WiFi.status() == WL_CONNECTED;
  online = wifi && broker;
  if (!joined && wifi) {
    joined = true;
    esp_mqtt_client_start(mqtt);
  }
  const int turned = take_clicks();
  const int came = heard;   // read once, since the next one can come at any moment
  bool changed = online != was_online || came != room;
  if (online && !was_online) told = false;
  was_online = online;
  room = came;
  if (turned != 0) {
    wanted = constrain(wanted + turned * CLICK, LOWEST, HIGHEST);
    changed = true;
  }
  // Heat from 0.3 degrees under the wanted temperature, until the room reaches it. It never heats
  // a room it knows nothing about.
  const bool was_heating = heating;
  if (room == UNKNOWN || room >= wanted) heating = false;
  else if (room <= wanted - 3) heating = true;
  if (room != UNKNOWN) heard_once = true;
  if (online && heard_once && (heating != was_heating || !told)) {
    told = true;
    esp_mqtt_client_publish(mqtt, HEAT_TOPIC, heating ? "on" : "off", 0, 1, 1);
  }
  if (changed || heating != was_heating) show();
  delay(20);
}
