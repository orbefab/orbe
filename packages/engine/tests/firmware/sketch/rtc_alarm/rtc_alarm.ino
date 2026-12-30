// RTClib on a DS3231: a new clock is set, then its two alarms wake the board from power-down sleep.
// The first comes at a second of the leap year's February, the second at the next whole minute. Then the
// square wave gives one falling edge a second.
#include <RTClib.h>
#include <Wire.h>
#include <avr/sleep.h>

const int alarmPin = 2;
RTC_DS3231 rtc;

void wake() {
  detachInterrupt(digitalPinToInterrupt(alarmPin));
}

void sleepUntilAlarm() {
  Serial.flush();
  set_sleep_mode(SLEEP_MODE_PWR_DOWN);
  noInterrupts();
  attachInterrupt(digitalPinToInterrupt(alarmPin), wake, LOW);
  sleep_enable();
  interrupts();
  sleep_cpu();
  sleep_disable();
}

void printNow(const __FlashStringHelper *what) {
  char text[] = "YYYY-MM-DD hh:mm:ss DDD";
  Serial.print(what);
  Serial.println(rtc.now().toString(text));
}

void setup() {
  pinMode(alarmPin, INPUT);
  Serial.begin(115200);
  if (!rtc.begin()) {
    Serial.println(F("no clock"));
    return;
  }
  Serial.println(rtc.lostPower() ? F("lost power") : F("kept time"));
  printNow(F("was "));
  rtc.adjust(DateTime(2028, 2, 28, 23, 59, 56));
  Serial.println(rtc.lostPower() ? F("lost power") : F("kept time"));
  rtc.disable32K();
  rtc.clearAlarm(1);
  rtc.clearAlarm(2);
  rtc.writeSqwPinMode(DS3231_OFF);
  rtc.setAlarm1(DateTime(2028, 2, 28, 23, 59, 58), DS3231_A1_Date);
  rtc.setAlarm2(DateTime(2028, 2, 28, 0, 0, 0), DS3231_A2_PerMinute);
  for (int alarm = 1; alarm <= 2; alarm++) {
    sleepUntilAlarm();
    Serial.print(rtc.alarmFired(1) ? F("1 ") : F("- "));
    Serial.print(rtc.alarmFired(2) ? F("2 ") : F("- "));
    printNow(F("woke "));
    rtc.clearAlarm(alarm);
  }
  Serial.print(F("temperature "));
  Serial.println(rtc.getTemperature());
  rtc.disableAlarm(1);
  rtc.disableAlarm(2);
  rtc.writeSqwPinMode(DS3231_SquareWave1Hz);
  for (int edge = 0; edge < 2; edge++) {
    while (digitalRead(alarmPin) == LOW) {
    }
    while (digitalRead(alarmPin) == HIGH) {
    }
    printNow(F("edge "));
  }
}

void loop() {
}
