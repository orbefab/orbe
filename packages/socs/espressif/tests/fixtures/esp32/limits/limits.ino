// Counts rises of GPIO16 twice each with IDF's pulse counter driver, up and then down, so the
// counter steps by 2 past each end of its 16 bits.
#include <driver/pulse_cnt.h>

volatile int reached[2];

bool IRAM_ATTR reach(pcnt_unit_handle_t, const pcnt_watch_event_data_t *event, void *) {
  int end = event->watch_point_value > 0;
  reached[end] = reached[end] + 1;
  return false;
}

void pulses(int count) {
  for (int i = 0; i < count; i++) {
    digitalWrite(16, HIGH);
    digitalWrite(16, LOW);
  }
}

void count(int low, int high) {
  reached[0] = reached[1] = 0;
  pcnt_unit_config_t config = {};
  config.low_limit = low;
  config.high_limit = high;
  pcnt_unit_handle_t unit;
  ESP_ERROR_CHECK(pcnt_new_unit(&config, &unit));
  pcnt_event_callbacks_t calls = {.on_reach = reach};
  ESP_ERROR_CHECK(pcnt_unit_register_event_callbacks(unit, &calls, NULL));
  pcnt_unit_add_watch_point(unit, low);
  pcnt_unit_add_watch_point(unit, high);
  pcnt_channel_handle_t channels[2];
  pcnt_chan_config_t pins = {.edge_gpio_num = 16, .level_gpio_num = -1};
  for (auto &channel : channels) ESP_ERROR_CHECK(pcnt_new_channel(unit, &pins, &channel));
  pinMode(16, OUTPUT);
  ESP_ERROR_CHECK(pcnt_unit_enable(unit));

  pcnt_channel_edge_action_t ways[] = {PCNT_CHANNEL_EDGE_ACTION_INCREASE, PCNT_CHANNEL_EDGE_ACTION_DECREASE};
  for (auto way : ways) {
    for (auto channel : channels) pcnt_channel_set_edge_action(channel, way, PCNT_CHANNEL_EDGE_ACTION_HOLD);
    ESP_ERROR_CHECK(pcnt_unit_clear_count(unit));
    ESP_ERROR_CHECK(pcnt_unit_start(unit));
    int before, at, after;
    pulses(16383);
    pcnt_unit_get_count(unit, &before);
    pulses(1);
    pcnt_unit_get_count(unit, &at);
    pulses(3);
    pcnt_unit_get_count(unit, &after);
    pcnt_unit_stop(unit);
    Serial.printf("%d, %d, %d: %d low and %d high\n", before, at, after, reached[0], reached[1]);
  }
  pcnt_unit_disable(unit);
  for (auto channel : channels) pcnt_del_channel(channel);
  pcnt_del_unit(unit);
}

void setup() {
  Serial.begin(115200);
  count(-32767, 32767);
  count(-32768, 32767);
  Serial.println("done");
}

void loop() {}
