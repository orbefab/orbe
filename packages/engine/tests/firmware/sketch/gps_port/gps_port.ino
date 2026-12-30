// TinyGPSPlus on a software serial port, as a maker writes it, and three common mistakes with it. A
// jumper from its pin to GND picks one:
//   D10  the port at 4800 baud, as TinyGPSPlus's own example has it
//   D11  a loop that waits 1 s at a time, longer than the port's 64 bytes last
//   D12  a second port begun after the first, which stops listening
#include <SoftwareSerial.h>
#include <TinyGPSPlus.h>

SoftwareSerial port(4, 3);
SoftwareSerial other(6, 5);
TinyGPSPlus gps;

void setup() {
  for (int pin = 10; pin <= 12; pin++) {
    pinMode(pin, INPUT_PULLUP);
  }
  Serial.begin(115200);
  port.begin(digitalRead(10) == LOW ? 4800 : 9600);
  if (digitalRead(12) == LOW) {
    other.begin(9600);
  }
}

void loop() {
  static unsigned long printed = 0;
  while (port.available() > 0) {
    gps.encode(port.read());
  }
  if (digitalRead(11) == LOW) {
    delay(1000);
  }
  if (millis() - printed < 1000) {
    return;
  }
  printed = millis();
  Serial.print(gps.charsProcessed() > 0 ? F("heard") : F("silent"));
  Serial.print(port.overflow() ? F(" overflow") : F(""));
  Serial.print(gps.failedChecksum() > 0 ? F(" broken") : F(""));
  if (gps.location.isValid() && gps.location.age() < 1500) {
    Serial.print(' ');
    Serial.print(gps.location.lat(), 6);
    Serial.print(' ');
    Serial.print(gps.location.lng(), 6);
    Serial.print(' ');
    Serial.print(gps.altitude.meters());
    Serial.print(' ');
    Serial.print(gps.speed.kmph());
    Serial.print(' ');
    Serial.print(gps.course.deg());
    Serial.print(' ');
    Serial.print(gps.satellites.value());
    Serial.print(' ');
    Serial.print(gps.date.value());
    Serial.print(' ');
    Serial.print(gps.time.value());
  } else {
    Serial.print(F(" no place"));
  }
  Serial.println();
}
