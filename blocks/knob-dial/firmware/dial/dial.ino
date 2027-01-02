// A dial on the Guition JC3636K718. LVGL 9.3 draws an arc and a value on the round 360 x 360
// ST77916 screen, from two draw buffers in PSRAM. Each detent of the knob moves the value by 5,
// from 0 to 100, and the ring of 12 LEDs lights in proportion. A tap on the glass switches the
// colour between warm and cool. The sketch redraws only when something changed and sleeps
// otherwise.
#include <Wire.h>
#include <lvgl.h>
#include "driver/spi_master.h"
#include "esp_heap_caps.h"
#include "esp_lcd_panel_io.h"
#include "esp_timer.h"
#include "glass_settings.h"

// A clockwise detent pulls the knob's EC1_B contact on GPIO1 low, and a counter-clockwise one
// its EC1_A contact on GPIO2. As that contact opens, the knob's lever swings back past its middle
// and touches both contacts again for a few microseconds, so a detent counts only once the lines
// have been still for SETTLE_US.
constexpr int CW_PIN = 1;
constexpr int CCW_PIN = 2;
constexpr uint64_t SETTLE_US = 1000;

constexpr int LCD_SCK = 11;
constexpr int LCD_CS = 12;
constexpr int LCD_D0 = 13;
constexpr int LCD_D1 = 14;
constexpr int LCD_D2 = 15;
constexpr int LCD_D3 = 16;
constexpr int LCD_RST = 17;
constexpr int LCD_BL = 21;  // high lights the backlight
constexpr int LCD_SIZE = 360;
constexpr int BUF_ROWS = 36;

constexpr int TOUCH_SDA = 9;
constexpr int TOUCH_SCL = 10;
constexpr int TOUCH_INT = 7;
constexpr int TOUCH_RST = 8;
constexpr uint8_t TOUCH_ADDR = 0x15;

constexpr int RING_PIN = 0;
constexpr int RING_LEDS = 12;

constexpr int STEP = 5;
constexpr int MAX_VALUE = 100;

// The ST77916 takes a 32-bit word before each QSPI write: an opcode, then the command.
constexpr uint32_t WRITE_CMD = 0x02;
constexpr uint32_t WRITE_COLOR = 0x32;

const uint8_t GLASS[] = {GLASS_SETTINGS_BYTES};

struct Mode {
  const char *name;
  uint32_t screen;
  uint8_t r, g, b;
};
const Mode MODES[2] = {
  {"warm", 0xff6000, 255, 96, 0},
  {"cool", 0x0080ff, 0, 128, 255},
};

static esp_lcd_panel_io_handle_t io;
static lv_display_t *display;
static lv_obj_t *arc;
static lv_obj_t *value_label;
static lv_obj_t *mode_label;
static TaskHandle_t loop_task;

static portMUX_TYPE contact_lock = portMUX_INITIALIZER_UNLOCKED;
static volatile int detents;
static esp_timer_handle_t settle_timer;
static volatile bool touch_pending;
static int touch_fingers;

static int value;
static int mode;
static int shown_mode = -1;
static rmt_data_t ring_bits[RING_LEDS * 24];

static void wake_from_isr()
{
  BaseType_t woken = pdFALSE;
  vTaskNotifyGiveFromISR(loop_task, &woken);
  portYIELD_FROM_ISR(woken);
}

// Every edge on either contact starts the wait again.
static void IRAM_ATTR contact_isr()
{
  esp_timer_stop(settle_timer);
  esp_timer_start_once(settle_timer, SETTLE_US);
}

// The lines are still. A contact that went low since the last time is one detent.
static void contacts_settled(void *)
{
  static bool was_low[2];
  bool low[2] = {digitalRead(CW_PIN) == LOW, digitalRead(CCW_PIN) == LOW};
  int step = (low[0] && !was_low[0]) - (low[1] && !was_low[1]);
  was_low[0] = low[0];
  was_low[1] = low[1];
  if (step == 0) return;
  portENTER_CRITICAL(&contact_lock);
  detents += step;
  portEXIT_CRITICAL(&contact_lock);
  xTaskNotifyGive(loop_task);
}

static void IRAM_ATTR touch_isr()
{
  touch_pending = true;
  wake_from_isr();
}

static void lcd_command(uint8_t cmd, const uint8_t *data, size_t len)
{
  ESP_ERROR_CHECK(esp_lcd_panel_io_tx_param(io, (int)(WRITE_CMD << 24 | (uint32_t)cmd << 8), data, len));
}

static bool flush_done(esp_lcd_panel_io_handle_t, esp_lcd_panel_io_event_data_t *, void *ctx)
{
  lv_display_flush_ready((lv_display_t *)ctx);
  return false;
}

static void flush(lv_display_t *d, const lv_area_t *area, uint8_t *pixels)
{
  // LVGL renders little-endian RGB565 and the panel reads it big-endian.
  lv_draw_sw_rgb565_swap(pixels, lv_area_get_size(area));
  const uint8_t columns[4] = {(uint8_t)(area->x1 >> 8), (uint8_t)area->x1, (uint8_t)(area->x2 >> 8), (uint8_t)area->x2};
  const uint8_t rows[4] = {(uint8_t)(area->y1 >> 8), (uint8_t)area->y1, (uint8_t)(area->y2 >> 8), (uint8_t)area->y2};
  lcd_command(0x2a, columns, 4);
  lcd_command(0x2b, rows, 4);
  size_t bytes = lv_area_get_size(area) * 2;
  ESP_ERROR_CHECK(esp_lcd_panel_io_tx_color(io, (int)(WRITE_COLOR << 24 | 0x2cu << 8), pixels, bytes));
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
  bus.data4_io_num = -1;
  bus.data5_io_num = -1;
  bus.data6_io_num = -1;
  bus.data7_io_num = -1;
  bus.max_transfer_sz = LCD_SIZE * BUF_ROWS * 2;
  ESP_ERROR_CHECK(spi_bus_initialize(SPI2_HOST, &bus, SPI_DMA_CH_AUTO));

  esp_lcd_panel_io_spi_config_t config = {};
  config.cs_gpio_num = LCD_CS;
  config.dc_gpio_num = -1;
  config.spi_mode = 0;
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

  const uint8_t madctl = 0x00;
  lcd_command(0x36, &madctl, 1);  // MADCTL: rows top to bottom, columns left to right
  const uint8_t colmod = 0x55;
  lcd_command(0x3a, &colmod, 1);  // COLMOD: 16 bits a pixel
  // What this glass needs, which ends with the screen awake and on. Without it the real one
  // shows stripes.
  for (const uint8_t *p = GLASS; p < GLASS + sizeof(GLASS); p += p[1] + 3) {
    lcd_command(p[0], p + 2, p[1]);
    delay(p[p[1] + 2]);
  }
}

static void touch_begin()
{
  pinMode(TOUCH_RST, OUTPUT);
  digitalWrite(TOUCH_RST, LOW);
  delay(10);
  digitalWrite(TOUCH_RST, HIGH);
  delay(50);
  Wire.begin(TOUCH_SDA, TOUCH_SCL, 400000);
  pinMode(TOUCH_INT, INPUT_PULLUP);
  attachInterrupt(TOUCH_INT, touch_isr, FALLING);
}

// Reads the finger count and the point from registers 0x02 to 0x06. Returns false when the
// controller does not answer.
static bool touch_read(int &fingers, int &x, int &y)
{
  Wire.beginTransmission(TOUCH_ADDR);
  Wire.write(0x02);
  if (Wire.endTransmission(false) != 0 || Wire.requestFrom((int)TOUCH_ADDR, 5) != 5) return false;
  uint8_t reg[5];
  for (int i = 0; i < 5; i++) reg[i] = Wire.read();
  fingers = reg[0] & 0x0f;
  x = (reg[1] & 0x0f) << 8 | reg[2];
  y = (reg[3] & 0x0f) << 8 | reg[4];
  return true;
}

// WS2812 bits at a 10 MHz RMT tick: a 1 is 0.8 us high and 0.4 us low, a 0 the reverse.
static void ring_show()
{
  const Mode &m = MODES[mode];
  int units = value * RING_LEDS;
  int full = units / MAX_VALUE;
  int part = units % MAX_VALUE;
  rmt_data_t *bit = ring_bits;
  for (int i = 0; i < RING_LEDS; i++) {
    int share = i < full ? MAX_VALUE : (i == full ? part : 0);
    uint8_t grb[3] = {(uint8_t)(m.g * share / MAX_VALUE), (uint8_t)(m.r * share / MAX_VALUE), (uint8_t)(m.b * share / MAX_VALUE)};
    for (int c = 0; c < 3; c++) {
      for (int b = 7; b >= 0; b--) {
        bool one = grb[c] >> b & 1;
        bit->level0 = 1;
        bit->duration0 = one ? 8 : 4;
        bit->level1 = 0;
        bit->duration1 = one ? 4 : 8;
        bit++;
      }
    }
  }
  rmtWrite(RING_PIN, ring_bits, RING_LEDS * 24, RMT_WAIT_FOR_EVER);
}

static void dial_build()
{
  lv_obj_t *screen = lv_screen_active();
  lv_obj_set_style_bg_color(screen, lv_color_black(), 0);
  lv_obj_set_style_bg_opa(screen, LV_OPA_COVER, 0);

  arc = lv_arc_create(screen);
  lv_obj_set_size(arc, 300, 300);
  lv_obj_center(arc);
  lv_arc_set_range(arc, 0, MAX_VALUE);
  lv_obj_set_style_arc_width(arc, 22, LV_PART_MAIN);
  lv_obj_set_style_arc_width(arc, 22, LV_PART_INDICATOR);
  lv_obj_set_style_arc_color(arc, lv_color_hex(0x303030), LV_PART_MAIN);
  lv_obj_remove_style(arc, nullptr, LV_PART_KNOB);
  lv_obj_remove_flag(arc, LV_OBJ_FLAG_CLICKABLE);

  value_label = lv_label_create(screen);
  lv_obj_set_style_text_font(value_label, &lv_font_montserrat_48, 0);
  lv_obj_set_style_text_color(value_label, lv_color_white(), 0);
  lv_obj_align(value_label, LV_ALIGN_CENTER, 0, -10);

  mode_label = lv_label_create(screen);
  lv_obj_set_style_text_font(mode_label, &lv_font_montserrat_28, 0);
  lv_obj_align(mode_label, LV_ALIGN_CENTER, 0, 50);
}

// Sets only what changed, so LVGL redraws only the areas that changed: a turn redraws the arc's
// moved span and the value, and a tap the arc and the mode text.
static void dial_show()
{
  const Mode &m = MODES[mode];
  lv_arc_set_value(arc, value);
  lv_label_set_text_fmt(value_label, "%d", value);
  if (mode != shown_mode) {
    lv_obj_set_style_arc_color(arc, lv_color_hex(m.screen), LV_PART_INDICATOR);
    lv_label_set_text(mode_label, m.name);
    lv_obj_set_style_text_color(mode_label, lv_color_hex(m.screen), 0);
    shown_mode = mode;
  }
  lv_refr_now(display);
  ring_show();
  Serial.printf("value=%d mode=%s\n", value, m.name);
}

void setup()
{
  Serial.begin(115200);
  loop_task = xTaskGetCurrentTaskHandle();

  rmtInit(RING_PIN, RMT_TX_MODE, RMT_MEM_NUM_BLOCKS_1, 10000000);
  lcd_begin();
  touch_begin();

  lv_init();
  lv_tick_set_cb([]() -> uint32_t { return millis(); });
  display = lv_display_create(LCD_SIZE, LCD_SIZE);
  size_t buf_bytes = LCD_SIZE * BUF_ROWS * 2;
  void *buf1 = heap_caps_malloc(buf_bytes, MALLOC_CAP_SPIRAM);
  void *buf2 = heap_caps_malloc(buf_bytes, MALLOC_CAP_SPIRAM);
  if (buf1 == nullptr || buf2 == nullptr) {
    Serial.println("no PSRAM for the draw buffers");
    for (;;) delay(1000);
  }
  lv_display_set_buffers(display, buf1, buf2, buf_bytes, LV_DISPLAY_RENDER_MODE_PARTIAL);
  lv_display_set_flush_cb(display, flush);
  esp_lcd_panel_io_callbacks_t callbacks = {};
  callbacks.on_color_trans_done = flush_done;
  ESP_ERROR_CHECK(esp_lcd_panel_io_register_event_callbacks(io, &callbacks, display));

  dial_build();
  dial_show();
  digitalWrite(LCD_BL, HIGH);

  pinMode(CW_PIN, INPUT_PULLUP);
  pinMode(CCW_PIN, INPUT_PULLUP);
  esp_timer_create_args_t settle = {};
  settle.callback = contacts_settled;
  settle.name = "knob";
  ESP_ERROR_CHECK(esp_timer_create(&settle, &settle_timer));
  attachInterrupt(CW_PIN, contact_isr, CHANGE);
  attachInterrupt(CCW_PIN, contact_isr, CHANGE);
  Serial.println("dial ready");
}

void loop()
{
  // Sleep until a contact or the touch controller wakes this task.
  ulTaskNotifyTake(pdTRUE, portMAX_DELAY);
  bool changed = false;

  portENTER_CRITICAL(&contact_lock);
  int turned = detents;
  detents = 0;
  portEXIT_CRITICAL(&contact_lock);
  if (turned != 0) {
    int next = constrain(value + turned * STEP, 0, MAX_VALUE);
    changed = next != value;
    value = next;
  }

  if (touch_pending) {
    touch_pending = false;
    int fingers, x, y;
    if (touch_read(fingers, x, y)) {
      if (fingers > 0 && touch_fingers == 0) {
        mode ^= 1;
        changed = true;
        Serial.printf("tap x=%d y=%d\n", x, y);
      }
      touch_fingers = fingers;
    }
  }

  if (changed) dial_show();
}
