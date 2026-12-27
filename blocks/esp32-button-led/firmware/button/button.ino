// Each press of a button on GPIO27 turns an LED on GPIO26 on or off, and prints which.
const int buttonPin = 27;
const int ledPin = 26;

bool on = false;
bool held = false;

void setup() {
  Serial.begin(115200);
  pinMode(buttonPin, INPUT_PULLUP);
  pinMode(ledPin, OUTPUT);
  Serial.println("ready");
}

void loop() {
  bool down = digitalRead(buttonPin) == LOW;
  if (down && !held) {
    on = !on;
    digitalWrite(ledPin, on ? HIGH : LOW);
    Serial.println(on ? "on" : "off");
  }
  held = down;
  delay(20);  // longer than the button's contacts bounce
}
