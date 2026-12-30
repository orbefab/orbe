// Shows how far the treasure is and which way to walk, and lights the LED close to it.
#include <LiquidCrystal_I2C.h>
#include <SoftwareSerial.h>
#include <TinyGPSPlus.h>
#include <Wire.h>

// Where the treasure is. In most maps on a computer, a right click on a spot gives its two numbers.
const double TREASURE_LATITUDE = 47.2942;
const double TREASURE_LONGITUDE = 8.5653;
const double CLOSE_METERS = 20;
const int ledPin = 2;

// D4 listens to the TX pin of the GPS. D3 would send, and stays unwired.
SoftwareSerial gpsSerial(4, 3);
TinyGPSPlus gps;
LiquidCrystal_I2C lcd(0x27, 16, 2);
unsigned long lastByte = 0;
bool shown = false;

void setup() {
  pinMode(ledPin, OUTPUT);
  lcd.init();
  lcd.backlight();
  lcd.print(F("Treasure finder"));
  gpsSerial.begin(9600);
}

void show(const char *first, const char *second) {
  char line[17];
  snprintf(line, sizeof line, "%-16s", first);
  lcd.setCursor(0, 0);
  lcd.print(line);
  snprintf(line, sizeof line, "%-16s", second);
  lcd.setCursor(0, 1);
  lcd.print(line);
}

void showTreasure() {
  // Without the sky the GPS stops sending a place, and the last one gets old.
  if (!gps.location.isValid() || gps.location.age() > 1500) {
    digitalWrite(ledPin, LOW);
    show("Looking for", "satellites...");
    return;
  }
  double here[] = {gps.location.lat(), gps.location.lng()};
  double meters = TinyGPSPlus::distanceBetween(here[0], here[1], TREASURE_LATITUDE, TREASURE_LONGITUDE);
  double course = TinyGPSPlus::courseTo(here[0], here[1], TREASURE_LATITUDE, TREASURE_LONGITUDE);
  bool close = meters <= CLOSE_METERS;
  digitalWrite(ledPin, close ? HIGH : LOW);
  char distance[17];
  if (meters < 10000) {
    snprintf(distance, sizeof distance, "Treasure %d m", (int)(meters + 0.5));
  } else {
    // No space before km, so that the far side of the world still fits on the line.
    snprintf(distance, sizeof distance, "Treasure %dkm", (int)(meters / 1000 + 0.5));
  }
  char way[17];
  snprintf(way, sizeof way, "Walk %s", TinyGPSPlus::cardinal(course));
  show(distance, close ? "Dig here!" : way);
}

void loop() {
  while (gpsSerial.available() > 0) {
    gps.encode(gpsSerial.read());
    lastByte = millis();
    shown = false;
  }
  // The GPS talks for half of each second. The display is slow, so it waits for the pause.
  if (!shown && lastByte > 0 && millis() - lastByte > 100) {
    showTreasure();
    shown = true;
  }
  if (millis() - lastByte > 3000) {
    digitalWrite(ledPin, LOW);
    show("No GPS data", "Check its wires");
    delay(500);
  }
}
