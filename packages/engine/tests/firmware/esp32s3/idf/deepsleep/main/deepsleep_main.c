// Sleeps deeply for 200 ms, then until GPIO4 goes low, then with nothing to wake it, and says at each
// start why it started and how long it slept.
#include <stdio.h>
#include <sys/time.h>
#include "driver/rtc_io.h"
#include "esp_attr.h"
#include "esp_sleep.h"
#include "esp_system.h"

static RTC_DATA_ATTR int boots;
static RTC_DATA_ATTR struct timeval fell;

void app_main(void)
{
    struct timeval now;
    gettimeofday(&now, NULL);
    const long slept = (now.tv_sec - fell.tv_sec) * 1000 + (now.tv_usec - fell.tv_usec) / 1000;
    boots++;
    printf("boot %d, reset %d, cause %d, slept %ld ms\n", boots, esp_reset_reason(), esp_sleep_get_wakeup_cause(),
           boots > 1 ? slept : 0);
    fflush(stdout);
    if (boots == 1) {
        ESP_ERROR_CHECK(esp_sleep_enable_timer_wakeup(200000));
    } else if (boots == 2) {
        ESP_ERROR_CHECK(esp_sleep_enable_ext1_wakeup_io(BIT64(GPIO_NUM_4), ESP_EXT1_WAKEUP_ANY_LOW));
    }
    gettimeofday(&fell, NULL);
    esp_deep_sleep_start();
}
