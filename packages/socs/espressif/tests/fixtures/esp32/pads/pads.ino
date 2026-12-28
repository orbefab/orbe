// Puts pads into each state a circuit can load, reads two, and at last takes a pin of the flash.
void setup() {
  Serial.begin(115200);
  pinMode(4, OUTPUT);
  digitalWrite(4, HIGH);
  pinMode(5, OUTPUT);
  digitalWrite(5, LOW);
  pinMode(16, OUTPUT);
  digitalWrite(16, HIGH);
  pinMode(18, INPUT_PULLUP);
  pinMode(19, INPUT_PULLDOWN);
  pinMode(21, INPUT);
  pinMode(35, INPUT);
  pinMode(34, INPUT_PULLUP);
  Serial.printf("35 reads %d, 32 reads %u mV\n", digitalRead(35), analogReadMilliVolts(32));
  delay(100);
  pinMode(6, OUTPUT);
}

void loop() {}
