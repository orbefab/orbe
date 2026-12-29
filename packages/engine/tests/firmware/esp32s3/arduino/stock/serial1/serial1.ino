// Serial1 restarts and changes its baud while a line is still on its way out. Then GPIO15 sends
// Serial2 one byte by hand, and pulls its line low for a moment after it.

void setup() {
  Serial.begin(115200);
  Serial1.begin(9600, SERIAL_8N1, 18, 17);
  Serial1.println("a line that end() cuts");
  delay(5);
  Serial1.end();
  Serial.println("ended");
  delay(30);
  Serial1.begin(9600, SERIAL_8N1, 18, 17);
  Serial1.println("a line that a new baud cuts");
  delay(5);
  Serial1.begin(38400);
  Serial1.println("a line at 38400");
  Serial1.flush();
  Serial1.println("a line that a restart cuts");
  delay(2);
  Serial1.end();
  Serial1.begin(9600, SERIAL_8N1, 18, 17);
  Serial1.println("the last line");
  Serial1.flush();

  pinMode(15, OUTPUT);
  digitalWrite(15, HIGH);
  Serial2.begin(9600, SERIAL_8N1, 16, -1);
  delay(1);
  noInterrupts();
  for (uint16_t frame = 'K' << 1 | 1 << 9; frame; frame >>= 1) {
    digitalWrite(15, frame & 1);
    delayMicroseconds(104);
  }
  digitalWrite(15, LOW);
  delayMicroseconds(20);
  digitalWrite(15, HIGH);
  interrupts();
  delay(50);
  Serial.printf("%d byte waits\ndone\n", Serial2.available());
}

void loop() {
  delay(100);
}
