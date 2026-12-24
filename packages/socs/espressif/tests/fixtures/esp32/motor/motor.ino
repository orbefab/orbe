// A servo on motor PWM 0 and a motor's two half bridges on motor PWM 1, with IDF's driver.
#include <driver/mcpwm_prelude.h>

struct Channel {
  mcpwm_timer_handle_t timer;
  mcpwm_oper_handle_t oper;
  mcpwm_cmpr_handle_t compare;
};

// A timer of `hertz` steps a second that counts up to `steps`, with one compare value.
Channel start(int group, uint32_t hertz, uint32_t steps, uint32_t first) {
  Channel channel;
  mcpwm_timer_config_t timer = {};
  timer.group_id = group;
  timer.clk_src = MCPWM_TIMER_CLK_SRC_DEFAULT;
  timer.resolution_hz = hertz;
  timer.count_mode = MCPWM_TIMER_COUNT_MODE_UP;
  timer.period_ticks = steps;
  ESP_ERROR_CHECK(mcpwm_new_timer(&timer, &channel.timer));
  mcpwm_operator_config_t oper = {};
  oper.group_id = group;
  ESP_ERROR_CHECK(mcpwm_new_operator(&oper, &channel.oper));
  ESP_ERROR_CHECK(mcpwm_operator_connect_timer(channel.oper, channel.timer));
  mcpwm_comparator_config_t compare = {};
  compare.flags.update_cmp_on_tez = true;
  ESP_ERROR_CHECK(mcpwm_new_comparator(channel.oper, &compare, &channel.compare));
  ESP_ERROR_CHECK(mcpwm_comparator_set_compare_value(channel.compare, first));
  return channel;
}

// A pin that rises, or falls with `inverted`, at 0 and goes back at the compare value.
void pin(Channel &channel, int gpio, bool inverted) {
  mcpwm_gen_handle_t gen;
  mcpwm_generator_config_t config = {};
  config.gen_gpio_num = gpio;
  config.flags.invert_pwm = inverted;
  ESP_ERROR_CHECK(mcpwm_new_generator(channel.oper, &config, &gen));
  ESP_ERROR_CHECK(mcpwm_generator_set_action_on_timer_event(
    gen, MCPWM_GEN_TIMER_EVENT_ACTION(MCPWM_TIMER_DIRECTION_UP, MCPWM_TIMER_EVENT_EMPTY,
                                      MCPWM_GEN_ACTION_HIGH)));
  ESP_ERROR_CHECK(mcpwm_generator_set_action_on_compare_event(
    gen, MCPWM_GEN_COMPARE_EVENT_ACTION(MCPWM_TIMER_DIRECTION_UP, channel.compare,
                                        MCPWM_GEN_ACTION_LOW)));
}

void run(Channel &channel) {
  ESP_ERROR_CHECK(mcpwm_timer_enable(channel.timer));
  ESP_ERROR_CHECK(mcpwm_timer_start_stop(channel.timer, MCPWM_TIMER_START_NO_STOP));
}

void setup() {
  Serial.begin(115200);
  Channel servo = start(0, 1000000, 20000, 1500);
  pin(servo, 18, false);
  run(servo);
  Channel motor = start(1, 10000000, 500, 100);
  pin(motor, 25, false);
  pin(motor, 26, true);
  run(motor);
  Serial.println("started");
  delay(50);
  mcpwm_comparator_set_compare_value(servo.compare, 2000);
  mcpwm_comparator_set_compare_value(motor.compare, 350);
  delay(50);
  Serial.println("changed");
}

void loop() {
  delay(1000);
}
