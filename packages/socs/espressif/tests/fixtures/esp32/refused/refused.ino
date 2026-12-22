// Uses one part of the chip for each letter it hears.
#include <SPI.h>
#include <Wire.h>
#include <driver/i2s_std.h>
#include <driver/twai.h>
#include <esp_sleep.h>

void i2s() {
  i2s_chan_handle_t tx;
  i2s_chan_config_t chan = I2S_CHANNEL_DEFAULT_CONFIG(I2S_NUM_0, I2S_ROLE_MASTER);
  i2s_new_channel(&chan, &tx, NULL);
  i2s_std_config_t std = {
    .clk_cfg = I2S_STD_CLK_DEFAULT_CONFIG(16000),
    .slot_cfg = I2S_STD_PHILIPS_SLOT_DEFAULT_CONFIG(I2S_DATA_BIT_WIDTH_16BIT, I2S_SLOT_MODE_MONO),
    .gpio_cfg = {.mclk = I2S_GPIO_UNUSED, .bclk = GPIO_NUM_26, .ws = GPIO_NUM_25,
                 .dout = GPIO_NUM_22, .din = I2S_GPIO_UNUSED, .invert_flags = {}},
  };
  i2s_channel_init_std_mode(tx, &std);
  i2s_channel_enable(tx);
}

void can() {
  twai_general_config_t general = TWAI_GENERAL_CONFIG_DEFAULT(GPIO_NUM_5, GPIO_NUM_4, TWAI_MODE_NORMAL);
  twai_timing_config_t timing = TWAI_TIMING_CONFIG_500KBITS();
  twai_filter_config_t filter = TWAI_FILTER_CONFIG_ACCEPT_ALL();
  twai_driver_install(&general, &timing, &filter);
  twai_start();
}

void scan() {
  const uint8_t pins[] = {34};
  analogContinuous(pins, 1, 10, 20000, NULL);
  analogContinuousStart();
}

void setup() {
  Serial.begin(115200);
  Serial.println("ready");
}

void loop() {
  int letter = Serial.read();
  switch (letter) {
    case 't': Serial.println(touchRead(4)); break;
    case 'd': dacWrite(25, 100); break;
    case 'i': i2s(); break;
    case 'c': can(); break;
    case 'z': esp_sleep_enable_timer_wakeup(100000); esp_deep_sleep_start(); break;
    case 'l': esp_sleep_enable_timer_wakeup(100000); esp_light_sleep_start(); break;
    case 'a': scan(); break;
    case 'w': Wire.begin(); Wire.beginTransmission(0x3c); Wire.endTransmission(); break;
    case 's': SPI.begin(); SPI.transfer(0x55); break;
    default: delay(1); return;
  }
  Serial.printf("%c done\n", letter);
}
