// KY-040 on an ESP32-S3: CLK on GPIO4, DT on GPIO5, SW on GPIO6. The module pulls CLK and DT
// up to 3V3; SW gets the S3's own pull-up. The pulse counter decodes the two contacts in
// hardware: one channel counts each CLK edge, up or down by DT's level, so it moves one per
// detent, clockwise up, without the CPU watching the pins.
#include <driver/pulse_cnt.h>

static const int PIN_CLK = 4;
static const int PIN_DT = 5;
static const int PIN_SW = 6;

static pcnt_unit_handle_t unit = nullptr;

void setup() {
  pinMode(PIN_SW, INPUT_PULLUP);
  Serial.begin(115200);

  pcnt_unit_config_t unit_cfg = {};
  unit_cfg.low_limit = -30000;
  unit_cfg.high_limit = 30000;
  ESP_ERROR_CHECK(pcnt_new_unit(&unit_cfg, &unit));

  // Ignore pulses shorter than 1 us, far shorter than a contact change.
  pcnt_glitch_filter_config_t filter_cfg = {};
  filter_cfg.max_glitch_ns = 1000;
  ESP_ERROR_CHECK(pcnt_unit_set_glitch_filter(unit, &filter_cfg));

  pcnt_chan_config_t chan_cfg = {};
  chan_cfg.edge_gpio_num = PIN_CLK;
  chan_cfg.level_gpio_num = PIN_DT;
  pcnt_channel_handle_t chan = nullptr;
  ESP_ERROR_CHECK(pcnt_new_channel(unit, &chan_cfg, &chan));
  // CLK falling with DT high, or rising with DT low, is a clockwise detent.
  ESP_ERROR_CHECK(pcnt_channel_set_edge_action(
      chan, PCNT_CHANNEL_EDGE_ACTION_DECREASE, PCNT_CHANNEL_EDGE_ACTION_INCREASE));
  ESP_ERROR_CHECK(pcnt_channel_set_level_action(
      chan, PCNT_CHANNEL_LEVEL_ACTION_KEEP, PCNT_CHANNEL_LEVEL_ACTION_INVERSE));

  ESP_ERROR_CHECK(pcnt_unit_enable(unit));
  ESP_ERROR_CHECK(pcnt_unit_clear_count(unit));
  ESP_ERROR_CHECK(pcnt_unit_start(unit));
  Serial.println("ready");
}

static int last_count = 0;
static int last_btn = 0;

void loop() {
  int btn = digitalRead(PIN_SW) == LOW ? 1 : 0;
  if (btn && !last_btn) {
    // A press zeroes the count.
    ESP_ERROR_CHECK(pcnt_unit_clear_count(unit));
  }
  int count = 0;
  ESP_ERROR_CHECK(pcnt_unit_get_count(unit, &count));
  if (count != last_count || btn != last_btn) {
    last_count = count;
    last_btn = btn;
    Serial.print("count=");
    Serial.print(count); // count / 2 on a board that gives two counts a click
    Serial.print(" btn=");
    Serial.println(btn);
  }
  delay(1);
}
