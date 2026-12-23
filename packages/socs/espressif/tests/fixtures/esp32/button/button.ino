// Lights an LED while a button to GND is held, and says each time it changes.
const int BUTTON = 4;
const int LED = 5;

void setup() {
  Serial.begin(115200);
  pinMode(BUTTON, INPUT_PULLUP);
  pinMode(LED, OUTPUT);
  Serial.println("ready");
}

void loop() {
  static bool was = false;
  bool held = digitalRead(BUTTON) == LOW;
  digitalWrite(LED, held);
  if (held != was) Serial.println(held ? "pressed" : "released");
  was = held;
  delay(10);
}
