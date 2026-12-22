// Blink and Serial, on the pin the Arduino examples use for a DevKitC's added LED.
const int LED = 2;

void setup() {
  Serial.begin(115200);
  pinMode(LED, OUTPUT);
  Serial.println("blink");
  Serial.println(3.1416, 4);
}

void loop() {
  digitalWrite(LED, HIGH);
  Serial.printf("on %lu\n", millis());
  delay(1000);
  digitalWrite(LED, LOW);
  Serial.printf("off %lu\n", millis());
  delay(1000);
}
