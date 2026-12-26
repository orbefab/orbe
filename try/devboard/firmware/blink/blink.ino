// Blinks the board's LED D1, on PB5 (pin 13), and says so on its serial header.
void setup() {
  Serial.begin(9600);
  pinMode(13, OUTPUT);
}

void loop() {
  digitalWrite(13, HIGH);
  Serial.println("led=on");
  delay(500);
  digitalWrite(13, LOW);
  Serial.println("led=off");
  delay(500);
}
