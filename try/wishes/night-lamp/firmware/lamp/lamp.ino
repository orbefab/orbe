// The darker the room, the brighter the lamp. Above about 200 lx it is off.
const uint8_t SENSOR = A0, LAMP = 9;

void setup() {
  Serial.begin(115200);
  pinMode(LAMP, OUTPUT);
}

void loop() {
  static unsigned long said = 0;
  int light = analogRead(SENSOR);
  int glow = constrain(map(light, 150, 760, 255, 0), 0, 255);
  analogWrite(LAMP, glow);
  if (millis() - said > 250) {
    said = millis();
    Serial.print("light ");
    Serial.print(light);
    Serial.print(" lamp ");
    Serial.println(glow);
  }
  delay(20);
}
