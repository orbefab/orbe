// The relay and its lamp are on from ON_HOUR to OFF_HOUR, by the clock module's time.
#include <LiquidCrystal_I2C.h>
#include <RTClib.h>
#include <Wire.h>

const int relayPin = 2;
const int ON_HOUR = 7;
const int OFF_HOUR = 21;

RTC_DS3231 rtc;
LiquidCrystal_I2C lcd(0x27, 16, 2);
int shownSecond = -1;

void setup() {
  pinMode(relayPin, OUTPUT);
  Serial.begin(9600);
  lcd.init();
  lcd.backlight();
  if (!rtc.begin()) {
    lcd.print(F("No clock found"));
    while (true) {
    }
  }
}

// Send the time once from the Serial Monitor, as 2026-03-14T06:59:55.
void setFromSerial() {
  char text[20] = "";
  if (Serial.available() > 0 && Serial.readBytes(text, 19) == 19) {
    DateTime sent(text);
    if (sent.isValid()) {
      rtc.adjust(sent);
    }
  }
}

void loop() {
  setFromSerial();
  if (rtc.lostPower()) {
    // Without the right time the lamp stays off.
    digitalWrite(relayPin, LOW);
    lcd.setCursor(0, 0);
    lcd.print(F("Set the clock"));
    delay(100);
    return;
  }
  DateTime now = rtc.now();
  if (now.second() != shownSecond) {
    shownSecond = now.second();
    bool on = now.hour() >= ON_HOUR && now.hour() < OFF_HOUR;
    digitalWrite(relayPin, on ? HIGH : LOW);
    char line[17];
    snprintf_P(line, sizeof line, PSTR("%02d:%02d:%02d        "), now.hour(), now.minute(), now.second());
    lcd.setCursor(0, 0);
    lcd.print(line);
    lcd.setCursor(0, 1);
    lcd.print(on ? F("Light on ") : F("Light off"));
  }
  delay(50);
}
