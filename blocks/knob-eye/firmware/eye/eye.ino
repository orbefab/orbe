// A robot's eye on the round screen of the Guition JC3636K718, an ESP32-S3 device. It looks where
// a finger touches the glass, its pupil narrows while it looks at something, and it blinks. A
// turn of the ring changes the color of the eye and of the 12 lights around the base, and the
// lights on the side it looks at glow the most. draw.h holds the eye's picture.
#include <Wire.h>
#include "driver/spi_master.h"
#include "esp_heap_caps.h"
#include "esp_lcd_panel_io.h"
#include "draw.h"

constexpr int CW_PIN = 1;    // low for a clockwise click of the ring
constexpr int CCW_PIN = 2;   // and for a counter-clockwise one

constexpr int LCD_SCK = 11, LCD_CS = 12, LCD_D0 = 13, LCD_D1 = 14, LCD_D2 = 15, LCD_D3 = 16;
constexpr int LCD_RST = 17, LCD_BL = 21;
constexpr int TOUCH_SDA = 9, TOUCH_SCL = 10, TOUCH_INT = 7, TOUCH_RST = 8;
constexpr uint8_t TOUCH_ADDR = 0x15;
constexpr int RING_PIN = 0;
constexpr int RING_LEDS = 12;

constexpr int FRAME_MS = 40;
constexpr int BUF_ROWS = 24;
constexpr float REACH = 58;           // how far the eye turns, in pixels
constexpr int BLINK_FRAMES = 6;

static esp_lcd_panel_io_handle_t io;
static uint16_t *rows[2];
static SemaphoreHandle_t row_free;
static rmt_data_t ring_bits[RING_LEDS * 24];

static portMUX_TYPE click_lock = portMUX_INITIALIZER_UNLOCKED;   // a click can come while the loop takes the count
static volatile int clicks;
static volatile bool touch_changed;
static volatile uint32_t last_click[2];

static EyeLook shown = {0, 0, PUPIL_WIDE, 1};
static float want_x, want_y;
static bool finger;
static int color;
static int blink_frame = -1;
static uint32_t last_blink, blink_after = 3200;

static void IRAM_ATTR click(int k, int step)
{
  uint32_t now = micros();
  if (now - last_click[k] < 5000) return;   // an edge this soon is the contact's bounce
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
static void IRAM_ATTR touch_isr() { touch_changed = true; }

static bool IRAM_ATTR row_sent(esp_lcd_panel_io_handle_t, esp_lcd_panel_io_event_data_t *, void *)
{
  BaseType_t woken = pdFALSE;
  xSemaphoreGiveFromISR(row_free, &woken);
  return woken == pdTRUE;
}

static void lcd_command(uint8_t cmd, const uint8_t *data, size_t len)
{
  ESP_ERROR_CHECK(esp_lcd_panel_io_tx_param(io, (int)(0x02u << 24 | (uint32_t)cmd << 8), data, len));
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
  bus.max_transfer_sz = EYE_SIZE * BUF_ROWS * 2;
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
  config.on_color_trans_done = row_sent;
  ESP_ERROR_CHECK(esp_lcd_new_panel_io_spi((esp_lcd_spi_bus_handle_t)SPI2_HOST, &config, &io));

  pinMode(LCD_RST, OUTPUT);
  digitalWrite(LCD_RST, LOW);
  delay(10);
  digitalWrite(LCD_RST, HIGH);
  delay(120);
  lcd_command(0x11, nullptr, 0);   // wake
  delay(120);
  const uint8_t madctl = 0x00, colmod = 0x55;
  lcd_command(0x36, &madctl, 1);
  lcd_command(0x3a, &colmod, 1);   // 16 bits a pixel
  lcd_command(0x21, nullptr, 0);   // this glass shows true colors inverted
  lcd_command(0x29, nullptr, 0);   // on
}

// Draws the box from (x0, y0) to (x1, y1), a band of rows at a time from two buffers.
static void draw_eye(int x0, int y0, int x1, int y1)
{
  eye_lids(shown.lid);
  const int width = x1 - x0 + 1;
  static int turn = 0;
  for (int y = y0; y <= y1; y += BUF_ROWS) {
    const int last = min(y + BUF_ROWS - 1, y1);
    xSemaphoreTake(row_free, portMAX_DELAY);
    uint16_t *buf = rows[turn];
    turn ^= 1;
    for (int k = y; k <= last; k++) eye_row(shown, k, x0, x1, buf + (k - y) * width);
    const uint8_t cols[4] = {(uint8_t)(x0 >> 8), (uint8_t)x0, (uint8_t)(x1 >> 8), (uint8_t)x1};
    const uint8_t band[4] = {(uint8_t)(y >> 8), (uint8_t)y, (uint8_t)(last >> 8), (uint8_t)last};
    lcd_command(0x2a, cols, 4);
    lcd_command(0x2b, band, 4);
    ESP_ERROR_CHECK(esp_lcd_panel_io_tx_color(io, (int)(0x32u << 24 | 0x2cu << 8), buf, (last - y + 1) * width * 2));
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

static void touch_read()
{
  Wire.beginTransmission(TOUCH_ADDR);
  Wire.write(0x02);
  if (Wire.endTransmission(false) != 0 || Wire.requestFrom((int)TOUCH_ADDR, 5) != 5) return;
  uint8_t reg[5];
  for (uint8_t &v : reg) v = Wire.read();
  finger = (reg[0] & 0x0f) > 0;
  if (!finger) {
    want_x = want_y = 0;
    return;
  }
  // The eye turns toward the finger, as far as it can.
  float dx = ((reg[1] & 0x0f) << 8 | reg[2]) - EYE_MID;
  float dy = ((reg[3] & 0x0f) << 8 | reg[4]) - EYE_MID;
  const float far = sqrtf(dx * dx + dy * dy);
  const float pull = far > 0 ? min(far * 0.62f, REACH) / far : 0;
  want_x = dx * pull;
  want_y = dy * pull;
}

// Light k sits at 30 degrees times k, counter-clockwise from the bottom of the glass.
static void ring_show()
{
  const EyeColor &c = EYE_COLORS[color];
  rmt_data_t *bit = ring_bits;
  for (int k = 0; k < RING_LEDS; k++) {
    const float a = k * (float)M_PI / 6;
    const float toward = (sinf(a) * shown.x + cosf(a) * shown.y) / REACH;
    float light = (0.42f + 0.58f * toward) * (1 - 0.8f * shown.lid);
    light = constrain(light, 0.06f, 1.0f);
    const uint8_t grb[3] = {(uint8_t)(c.g * light), (uint8_t)(c.r * light), (uint8_t)(c.b * light)};
    for (uint8_t v : grb) {
      for (int b = 7; b >= 0; b--, bit++) {
        const bool one = v >> b & 1;
        bit->level0 = 1;
        bit->duration0 = one ? 8 : 4;
        bit->level1 = 0;
        bit->duration1 = one ? 4 : 8;
      }
    }
  }
  rmtWrite(RING_PIN, ring_bits, RING_LEDS * 24, RMT_WAIT_FOR_EVER);
}

void setup()
{
  Serial.begin(115200);
  rmtInit(RING_PIN, RMT_TX_MODE, RMT_MEM_NUM_BLOCKS_1, 10000000);
  row_free = xSemaphoreCreateCounting(2, 2);
  for (uint16_t *&buf : rows) buf = (uint16_t *)heap_caps_malloc(EYE_SIZE * BUF_ROWS * 2, MALLOC_CAP_DMA);
  if (!rows[0] || !rows[1] || !eye_begin()) {
    Serial.println("no memory for the eye");
    for (;;) delay(1000);
  }
  paint_iris(EYE_COLORS[color]);
  lcd_begin();
  touch_begin();
  draw_eye(0, 0, EYE_SIZE - 1, EYE_SIZE - 1);   // shut
  digitalWrite(LCD_BL, HIGH);
  pinMode(CW_PIN, INPUT_PULLUP);
  pinMode(CCW_PIN, INPUT_PULLUP);
  attachInterrupt(CW_PIN, cw_isr, FALLING);
  attachInterrupt(CCW_PIN, ccw_isr, FALLING);
  blink_frame = BLINK_FRAMES / 2;               // and it opens
  Serial.println("eye awake");
}

void loop()
{
  const uint32_t started = millis();
  const EyeLook was = shown;
  bool all = false;

  if (touch_changed) {
    touch_changed = false;
    touch_read();
  }
  const int turned = take_clicks();
  if (turned != 0) {
    color = ((color + turned) % EYE_COLOR_COUNT + EYE_COLOR_COUNT) % EYE_COLOR_COUNT;
    Serial.printf("color %s\n", EYE_COLORS[color].name);
    paint_iris(EYE_COLORS[color]);
    all = true;
  }

  // Ease half of the way each frame, and land when it is close.
  auto ease = [](float &v, float to) { v = fabsf(to - v) < 1.5f ? to : v + (to - v) * 0.5f; };
  ease(shown.x, want_x);
  ease(shown.y, want_y);
  ease(shown.pupil, finger ? PUPIL_SMALL : PUPIL_WIDE);

  if (blink_frame < 0 && started - last_blink >= blink_after) blink_frame = 0;
  if (blink_frame >= 0) {
    const float lids[BLINK_FRAMES + 1] = {0.35f, 0.8f, 1, 1, 0.7f, 0.3f, 0};
    shown.lid = lids[blink_frame];
    if (++blink_frame > BLINK_FRAMES) {
      blink_frame = -1;
      last_blink = started;
      blink_after = 2600 + (hash32(started) & 2047);
    }
  }

  if (all || shown.lid != was.lid) {
    draw_eye(0, 0, EYE_SIZE - 1, EYE_SIZE - 1);
    ring_show();
  } else if (shown.x != was.x || shown.y != was.y || shown.pupil != was.pupil) {
    // Only the box the iris leaves and the one it moves to.
    const int reach = IRIS_R + 2;
    draw_eye(max(0, EYE_MID + (int)min(was.x, shown.x) - reach), max(0, EYE_MID + (int)min(was.y, shown.y) - reach),
             min(EYE_SIZE - 1, EYE_MID + (int)max(was.x, shown.x) + reach), min(EYE_SIZE - 1, EYE_MID + (int)max(was.y, shown.y) + reach));
    ring_show();
  }
  const uint32_t took = millis() - started;
  delay(took < FRAME_MS ? FRAME_MS - took : 1);
}
