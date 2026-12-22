// Counts this chip's own PWM with IDF's pulse counter driver: 40 MHz past the counter's limits, and
// 1 MHz while GPIO19 is high, up and then down through 0.
#include <driver/pulse_cnt.h>
#include <esp_rom_gpio.h>
#include <soc/gpio_sig_map.h>

volatile int reached[4];

bool IRAM_ATTR reach(pcnt_unit_handle_t, const pcnt_watch_event_data_t *event, void *) {
  switch (event->watch_point_value) {
    case 10000: reached[0] = reached[0] + 1; break;
    case 2500: reached[1] = reached[1] + 1; break;
    case 0: reached[2] = reached[2] + 1; break;
    case -300: reached[3] = reached[3] + 1; break;
  }
  return false;
}

pcnt_unit_handle_t unit(int low, int high) {
  pcnt_unit_config_t config = {};
  config.low_limit = low;
  config.high_limit = high;
  config.flags.accum_count = true;
  pcnt_unit_handle_t unit;
  ESP_ERROR_CHECK(pcnt_new_unit(&config, &unit));
  pcnt_event_callbacks_t calls = {.on_reach = reach};
  ESP_ERROR_CHECK(pcnt_unit_register_event_callbacks(unit, &calls, NULL));
  return unit;
}

void start(pcnt_unit_handle_t unit) {
  ESP_ERROR_CHECK(pcnt_unit_enable(unit));
  ESP_ERROR_CHECK(pcnt_unit_clear_count(unit));
  ESP_ERROR_CHECK(pcnt_unit_start(unit));
}

int count(pcnt_unit_handle_t unit) {
  int count;
  ESP_ERROR_CHECK(pcnt_unit_get_count(unit, &count));
  return count;
}

void setup() {
  Serial.begin(115200);
  pinMode(19, OUTPUT);
  ledcAttach(21, 1000000, 6);
  ledcWrite(21, 32);
  gpio_input_enable(GPIO_NUM_19);
  gpio_input_enable(GPIO_NUM_21);
  pcnt_channel_handle_t channel;
  pcnt_chan_config_t none = {.edge_gpio_num = -1, .level_gpio_num = -1};

  // Unit 0 takes the rises of the 40 MHz.
  pcnt_unit_handle_t fast = unit(-1, 10000);
  ESP_ERROR_CHECK(pcnt_new_channel(fast, &none, &channel));
  pcnt_channel_set_edge_action(channel, PCNT_CHANNEL_EDGE_ACTION_INCREASE, PCNT_CHANNEL_EDGE_ACTION_HOLD);
  ledcAttach(18, 40000000, 1);
  ledcWrite(18, 1);
  gpio_input_enable(GPIO_NUM_18);
  esp_rom_gpio_connect_in_signal(18, PCNT_SIG_CH0_IN0_IDX, false);
  pcnt_unit_add_watch_point(fast, 10000);
  pcnt_unit_add_watch_point(fast, 2500);
  start(fast);
  delayMicroseconds(1000);
  pcnt_unit_stop(fast);
  int rises = count(fast);
  ledcWrite(18, 0);
  Serial.printf("40 MHz: %d in 1 ms, %d at 10000, %d at 2500\n", rises, reached[0], reached[1]);
  Serial.printf("stopped: %d\n", count(fast) - rises);

  // Unit 1 takes both edges of the 1 MHz, and GPIO19 lets them count.
  pcnt_unit_handle_t gated = unit(-3000, 3000);
  ESP_ERROR_CHECK(pcnt_new_channel(gated, &none, &channel));
  pcnt_channel_set_edge_action(channel, PCNT_CHANNEL_EDGE_ACTION_INCREASE, PCNT_CHANNEL_EDGE_ACTION_INCREASE);
  pcnt_channel_set_level_action(channel, PCNT_CHANNEL_LEVEL_ACTION_KEEP, PCNT_CHANNEL_LEVEL_ACTION_HOLD);
  esp_rom_gpio_connect_in_signal(21, PCNT_SIG_CH0_IN1_IDX, false);
  esp_rom_gpio_connect_in_signal(19, PCNT_CTRL_CH0_IN1_IDX, false);
  pcnt_unit_add_watch_point(gated, 0);
  pcnt_unit_add_watch_point(gated, -300);
  start(gated);
  delay(1);
  Serial.printf("shut: %d\n", count(gated));
  digitalWrite(19, HIGH);
  delayMicroseconds(100);
  digitalWrite(19, LOW);
  Serial.printf("up: %d\n", count(gated));
  // Inverted while GPIO19 is high, so it now counts down.
  pcnt_channel_set_level_action(channel, PCNT_CHANNEL_LEVEL_ACTION_INVERSE, PCNT_CHANNEL_LEVEL_ACTION_HOLD);
  digitalWrite(19, HIGH);
  delayMicroseconds(300);
  digitalWrite(19, LOW);
  Serial.printf("down: %d, %d at 0, %d at -300\n", count(gated), reached[2], reached[3]);

  // A filter that drops pulses under 600 ns drops all of them.
  pcnt_unit_stop(gated);
  pcnt_unit_disable(gated);
  pcnt_glitch_filter_config_t filter = {.max_glitch_ns = 600};
  ESP_ERROR_CHECK(pcnt_unit_set_glitch_filter(gated, &filter));
  start(gated);
  digitalWrite(19, HIGH);
  delayMicroseconds(100);
  Serial.printf("filtered: %d\n", count(gated));
  Serial.println("done");
}

void loop() {}
