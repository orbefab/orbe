// A stock sketch that reads GPIO34 on ADC1 and GPIO4 on ADC2 before Wi-Fi starts, while it runs
// and once it is off, with Arduino's calls and once with IDF's, which gives its error. While
// it is joined it also asks IDF for the network's clock.
#include <WiFi.h>
#include <esp_adc/adc_oneshot.h>
#include <esp_wifi.h>

static void read_both(const char *when) {
  int one = analogRead(34), two = analogRead(4);
  uint32_t one_mv = analogReadMilliVolts(34), two_mv = analogReadMilliVolts(4);
  Serial.printf("%s adc1 %d %lu adc2 %d %lu\n", when, one, one_mv, two, two_mv);
}

void setup() {
  Serial.begin(115200);
  Serial.println("ready");
  read_both("off");

  WiFi.mode(WIFI_STA);
  read_both("started");
  WiFi.begin("orbe", "orbe-password");
  while (WiFi.status() != WL_CONNECTED) {
    delay(50);
  }
  delay(500);
  read_both("joined");
  Serial.printf("tsf %lld at %lu ms\n", esp_wifi_get_tsf_time(WIFI_IF_STA), millis());

  // Takes ADC2 from Arduino, and reads it as an IDF program does.
  pinMode(4, INPUT);
  adc_oneshot_unit_handle_t unit;
  adc_oneshot_unit_init_cfg_t init = {.unit_id = ADC_UNIT_2};
  adc_oneshot_chan_cfg_t channel = {.atten = ADC_ATTEN_DB_12, .bitwidth = ADC_BITWIDTH_12};
  ESP_ERROR_CHECK(adc_oneshot_new_unit(&init, &unit));
  ESP_ERROR_CHECK(adc_oneshot_config_channel(unit, ADC_CHANNEL_0, &channel));
  int raw = -1;
  esp_err_t err = adc_oneshot_read(unit, ADC_CHANNEL_0, &raw);
  Serial.printf("idf %s %d\n", esp_err_to_name(err), raw);
  ESP_ERROR_CHECK(adc_oneshot_del_unit(unit));

  WiFi.mode(WIFI_OFF);
  read_both("over");
}

void loop() {
  delay(1000);
}
