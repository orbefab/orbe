// Lights an LED when a plant needs water, with a capacitive soil moisture sensor on A0.

const int sensorPin = A0;
const int ledPin = 2;

// What A0 reads with the sensor in dry soil and in wet soil. Every sensor differs: print
// analogRead(A0) with yours in each, and write your two numbers here.
const int dryReading = 587;
const int wetReading = 284;

// The LED comes on under waterBelow percent and stays on until the soil is over wateredAbove.
const int waterBelow = 30;
const int wateredAbove = 40;

bool thirsty = false;
int lastPercent = -1;

void setup() {
  Serial.begin(115200);
  pinMode(ledPin, OUTPUT);
  // The sensor's output climbs for about 1 s after power-on and reads too wet until then.
  delay(2000);
}

void loop() {
  int reading = analogRead(sensorPin);
  // The reading falls as the soil gets wetter.
  int percent = constrain(map(reading, dryReading, wetReading, 0, 100), 0, 100);

  if (percent < waterBelow) {
    thirsty = true;
  } else if (percent > wateredAbove) {
    thirsty = false;
  }
  digitalWrite(ledPin, thirsty ? HIGH : LOW);

  if (percent != lastPercent) {
    lastPercent = percent;
    Serial.print("soil=");
    Serial.print(percent);
    Serial.println(thirsty ? "% water me" : "% fine");
  }
  delay(500);
}
