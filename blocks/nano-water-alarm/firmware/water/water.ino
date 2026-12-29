// Beeps while a water level sensor on A0 is wet, with a passive buzzer on D8.

const int sensorPin = A0;
const int buzzerPin = 8;

// A0 reads 0 on a dry sensor and jumps up at the first water. Boards and water differ: read the
// numbers this sketch prints with yours dry and wet, and pick two in between.
const int wetReading = 200;  // Beep from here up.
const int dryReading = 100;  // Stop from here down.

bool wet = false;
bool beeping = false;
unsigned long lastPrint = 0;
unsigned long lastBeep = 0;

void setup() {
  Serial.begin(115200);
}

void loop() {
  unsigned long now = millis();
  int reading = analogRead(sensorPin);

  if (reading >= wetReading) {
    wet = true;
  } else if (reading <= dryReading) {
    wet = false;
  }

  if (!wet) {
    noTone(buzzerPin);
    beeping = false;
  } else if (!beeping || now - lastBeep >= 600) {
    // 300 ms on, 300 ms off.
    tone(buzzerPin, 2000, 300);
    beeping = true;
    lastBeep = now;
  }

  if (now - lastPrint >= 500) {
    lastPrint = now;
    Serial.print("A0=");
    Serial.print(reading);
    Serial.println(wet ? " water!" : " dry");
  }
}
